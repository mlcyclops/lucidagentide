// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/ask_lucid_screen.ts` (P-ASKLUCID.3, ADR-0584): what is on the user's screen, as
//! text Lucid can read. [`normalize_screen`] is the only way a digest is built: before it is sent, and
//! again on the engine when it arrives, because the engine never trusts a shape it was posted.
//!
//! WHAT IS NEVER IN A DIGEST: anything the user typed (the collector skips input, textarea and password
//! values), and anything shaped like a key or token ([`redact_secrets`], applied to every string here).
//!
//! Lengths and cuts count UTF-16 units. A cut never splits a
//! char: a surrogate pair that would straddle it is dropped whole.

use std::borrow::Cow;
use std::sync::LazyLock;

use lucid_session::util::{is_js_ws, js_trim, len_utf16, slice_utf16};
use regex::{Captures, Regex};
use serde::Serialize;
use serde_json::Value;

/// One visible surface: a dialog, the fleet grid, the chat, a preview panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScreenSurface {
    /// What kind of surface it is: "Dialog", "Fleet grid", "Chat", "Preview panel"...
    pub kind: String,
    /// Its own title, when it has one.
    pub title: String,
    /// Its visible text, line by line.
    pub text: String,
}

/// The page shown in the Preview panel, as its own inspect bridge reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScreenPreview {
    /// The panel tab showing the page.
    pub tab: String,
    /// The page title.
    pub title: String,
    /// The page address.
    pub url: String,
    /// The page's visible text.
    pub text: String,
    /// The page's heading texts.
    pub headings: Vec<String>,
    /// The page's script errors.
    pub errors: Vec<String>,
}

/// What is on the screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScreenDigest {
    /// Top surface first: a dialog comes before the panel it covers.
    pub surfaces: Vec<ScreenSurface>,
    /// Short harness-written facts: the role, whether a turn is running, the window size.
    pub facts: Vec<String>,
    /// The Preview panel page, when it shows one.
    pub preview: Option<ScreenPreview>,
    /// No picture of this screen may go: its text holds something shaped like a key, looked at before anything was
    /// cut or left out, or the window could not look at all of it.
    #[serde(rename = "noPicture")]
    pub no_picture: bool,
}

impl ScreenDigest {
    /// `hasScreenText`: whether it holds text of the screen. Facts and titles alone do not say what a picture shows.
    #[must_use]
    pub fn has_text(&self) -> bool {
        self.surfaces.iter().any(|s| !s.text.is_empty())
            || self.preview.as_ref().is_some_and(|p| !p.text.is_empty())
    }
}

/// The digest as the text Lucid is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScreenContext {
    /// The text.
    pub text: String,
    /// How many surfaces it holds, the preview page included.
    pub surfaces: usize,
}

/// The bounds every digest obeys. See [`SCREEN_LIMITS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenLimits {
    /// Surfaces kept.
    pub surfaces: usize,
    /// Characters of a surface's kind.
    pub kind: usize,
    /// Characters of a surface or page title.
    pub title: usize,
    /// Characters of visible text kept per surface.
    pub text: usize,
    /// Characters of visible text kept across all surfaces.
    pub total: usize,
    /// Facts kept.
    pub facts: usize,
    /// Characters of one fact.
    pub fact: usize,
    /// Characters of preview page text.
    pub preview_text: usize,
    /// Headings kept.
    pub headings: usize,
    /// Characters of one heading.
    pub heading: usize,
    /// Script errors kept.
    pub errors: usize,
    /// Characters of one script error.
    pub error: usize,
}

/// The bounds in force.
pub const SCREEN_LIMITS: ScreenLimits = ScreenLimits {
    surfaces: 8,
    kind: 40,
    title: 120,
    text: 1800,
    total: 7000,
    facts: 8,
    fact: 160,
    preview_text: 1400,
    headings: 12,
    heading: 120,
    errors: 5,
    error: 200,
};

/// What is written where a secret was removed.
pub const REDACTED: &str = "[redacted]";

/// The compiled patterns of [`redact_secrets`]. `(?-u:\b)` and `(?i-u:..)` keep the ASCII word
/// boundary and ASCII case folding of a JavaScript regex without the `u` flag, and
/// `[\s\x{FEFF}--\x{85}]` is JavaScript's `\s`.
struct Patterns {
    /// Shapes that are keys, tokens or credentials wherever they appear.
    shapes: Vec<Regex>,
    /// The label and separator of `password: hunter2`; [`secret_value_len`] checks what follows.
    label: Regex,
    /// A long unbroken run of key-like characters. No slash, so a file path is never one run.
    long_run: Regex,
}

impl Patterns {
    fn compile() -> Result<Self, regex::Error> {
        let shapes = [
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)",
            // A JSON web token.
            r"(?-u:\b)eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
            r"(?-u:\b)(?:sk|pk|rk)-[A-Za-z0-9_-]{16,}",
            r"(?-u:\b)(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}",
            r"(?-u:\b)github_pat_[A-Za-z0-9_]{20,}",
            r"(?-u:\b)xox[abeprs]-[A-Za-z0-9-]{10,}",
            r"(?-u:\b)AKIA[0-9A-Z]{16}(?-u:\b)",
            r"(?-u:\b)AIza[0-9A-Za-z_-]{30,}",
            r"(?-u:\b)(?i-u:Bearer)[\s\x{FEFF}--\x{85}]+[A-Za-z0-9._~+/=-]{16,}",
        ];
        Ok(Self {
            shapes: shapes
                .into_iter()
                .map(Regex::new)
                .collect::<Result<_, _>>()?,
            label: Regex::new(
                r"(?-u:\b)(?i-u:pass(?:word|wd|phrase)?|secret|token|api[ _-]?key|access[ _-]?key|auth(?:orization)?)[\s\x{FEFF}--\x{85}]*[:=][\s\x{FEFF}--\x{85}]*",
            )?,
            long_run: Regex::new(r"[A-Za-z0-9+_=-]{32,}")?,
        })
    }
}

static PATTERNS: LazyLock<Option<Patterns>> = LazyLock::new(|| Patterns::compile().ok());

/// The byte length of the secret value at the start of `rest`, or `None` when there is none. This matches
/// `(?!\[redacted\])("[^"\n]{4,}"|'[^'\n]{4,}'|[^\s,;]{6,})`, written by hand: the `regex`
/// crate has no lookahead. Its counts are chars.
fn secret_value_len(rest: &str) -> Option<usize> {
    if rest
        .get(..REDACTED.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(REDACTED))
    {
        return None;
    }
    if let Some(quote @ ('"' | '\'')) = rest.chars().next()
        && let Some(end) = rest[1..].find([quote, '\n'])
        && rest[1 + end..].starts_with(quote)
        && len_utf16(&rest[1..=end]) >= 4
    {
        return Some(end + 2);
    }
    let end = rest
        .find(|c| is_js_ws(c) || c == ',' || c == ';')
        .unwrap_or(rest.len());
    (len_utf16(&rest[..end]) >= 6).then_some(end)
}

/// `password: hunter2`, `api_key=abc123`: the label stays, the value goes.
fn redact_labelled(text: &str, label: &Regex) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut copied, mut from) = (0, 0);
    while let Some(found) = label.find_at(text, from) {
        if let Some(len) = secret_value_len(&text[found.end()..]) {
            out.push_str(&text[copied..found.end()]);
            out.push_str(REDACTED);
            copied = found.end() + len;
            from = copied;
        } else {
            // A label starts with an ASCII letter, so one byte on is a char boundary.
            from = found.start() + 1;
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// `text` with anything shaped like a key, token or password value replaced by `[redacted]`. It errs
/// toward removing: a long run goes when it is random-looking (upper case, lower case and digits
/// together) or a hash of 40 or more hex digits. A file path, a kebab-case name and a UUID stay.
///
/// Fail-closed: if the patterns cannot be built, the whole text is withheld.
pub fn redact_secrets(text: &str) -> String {
    let Some(patterns) = PATTERNS.as_ref() else {
        return REDACTED.to_owned();
    };
    let mut out = Cow::Borrowed(text);
    for shape in &patterns.shapes {
        if shape.is_match(&out) {
            out = Cow::Owned(shape.replace_all(&out, REDACTED).into_owned());
        }
    }
    let out = redact_labelled(&out, &patterns.label);
    patterns
        .long_run
        .replace_all(&out, |found: &Captures<'_>| {
            let run = &found[0];
            let hash = run.len() >= 40 && run.bytes().all(|b| b.is_ascii_hexdigit());
            let random = run.bytes().any(|b| b.is_ascii_uppercase())
                && run.bytes().any(|b| b.is_ascii_lowercase())
                && run.bytes().any(|b| b.is_ascii_digit());
            if hash || random { REDACTED } else { run }.to_owned()
        })
        .into_owned()
}

/// C0 controls except tab and newline, DEL, and the Unicode line and paragraph separators.
fn is_control(c: char) -> bool {
    matches!(
        c,
        '\0'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}' | '\u{2028}' | '\u{2029}'
    )
}

/// Every run of `gap` chars becomes one space; runs at either end are dropped.
fn collapse(s: &str, gap: impl Fn(char) -> bool) -> String {
    s.split(gap)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// One line, bounded and redacted. Anything but a string is empty.
fn line(v: &Value, max: usize) -> String {
    let raw = v.as_str().unwrap_or_default();
    let s = redact_secrets(&collapse(raw, |c| is_js_ws(c) || is_control(c)));
    if len_utf16(&s) > max {
        format!("{}…", slice_utf16(&s, max - 1))
    } else {
        s
    }
}

/// Many lines, bounded and redacted: runs of spaces collapse, blank lines and repeated lines are
/// dropped. Also returns the length the total budget spends:
/// it is one more than the text's own when the cut dropped half a surrogate pair.
fn lines(v: &Value, max: usize) -> (String, usize) {
    let mut kept: Vec<String> = Vec::new();
    for raw in v.as_str().unwrap_or_default().split('\n') {
        let spaced = collapse(raw, |c| c == ' ' || c == '\t' || is_control(c));
        let l = js_trim(&spaced);
        if !l.is_empty() && kept.last().is_none_or(|last| last != l) {
            kept.push(l.to_owned());
        }
    }
    let s = redact_secrets(&kept.join("\n"));
    let units = len_utf16(&s);
    if units <= max {
        return (s, units);
    }
    let cut = format!("\n[cut: {} more characters]", units - max);
    let spent = max + cut.len();
    (format!("{}{cut}", slice_utf16(&s, max)), spent)
}

/// Up to `count` distinct non-empty lines from an array; anything else is no lines.
fn list(v: &Value, count: usize, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in v.as_array().into_iter().flatten() {
        let l = line(item, max);
        if !l.is_empty() && !out.contains(&l) {
            out.push(l);
        }
        if out.len() >= count {
            break;
        }
    }
    out
}

/// Whether any string in `v` holds something shaped like a key, so also in what the digest cuts or leaves out.
fn holds_secret(v: &Value) -> bool {
    match v {
        Value::String(s) => {
            let spaced = collapse(s, |c| c == ' ' || c == '\t' || is_control(c));
            redact_secrets(&spaced).contains(REDACTED)
        }
        Value::Array(all) => all.iter().any(holds_secret),
        Value::Object(map) => map.values().any(holds_secret),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

/// A digest from whatever was collected or posted, or `None` when it holds nothing. Every string is
/// bounded and redacted, unknown fields are dropped, and the total text is capped with the TOP surfaces
/// winning, so a long chat underneath cannot crowd out the dialog the user is looking at.
pub fn normalize_screen(raw: &Value) -> Option<ScreenDigest> {
    // Indexing a `Value` that lacks the field, or is no object, gives `Null`: every field reads empty.
    let mut surfaces = Vec::new();
    let mut budget = SCREEN_LIMITS.total;
    for item in raw["surfaces"].as_array().into_iter().flatten() {
        if surfaces.len() >= SCREEN_LIMITS.surfaces {
            break;
        }
        let mut kind = line(&item["kind"], SCREEN_LIMITS.kind);
        if kind.is_empty() {
            "Panel".clone_into(&mut kind);
        }
        let title = line(&item["title"], SCREEN_LIMITS.title);
        let (text, spent) = if budget > 0 {
            lines(&item["text"], SCREEN_LIMITS.text.min(budget))
        } else {
            (String::new(), 0)
        };
        if title.is_empty() && text.is_empty() {
            continue;
        }
        budget = budget.saturating_sub(spent);
        surfaces.push(ScreenSurface { kind, title, text });
    }
    let p = &raw["preview"];
    let preview = Some(ScreenPreview {
        tab: line(&p["tab"], 60),
        title: line(&p["title"], SCREEN_LIMITS.title),
        url: line(&p["url"], 300),
        text: lines(&p["text"], SCREEN_LIMITS.preview_text).0,
        headings: list(
            &p["headings"],
            SCREEN_LIMITS.headings,
            SCREEN_LIMITS.heading,
        ),
        errors: list(&p["errors"], SCREEN_LIMITS.errors, SCREEN_LIMITS.error),
    })
    // A tab name alone is no page.
    .filter(|p| {
        !(p.title.is_empty()
            && p.url.is_empty()
            && p.text.is_empty()
            && p.headings.is_empty()
            && p.errors.is_empty())
    });
    let facts = list(&raw["facts"], SCREEN_LIMITS.facts, SCREEN_LIMITS.fact);
    if surfaces.is_empty() && preview.is_none() && facts.is_empty() {
        return None;
    }
    Some(ScreenDigest {
        surfaces,
        facts,
        preview,
        no_picture: raw["noPicture"] == true || holds_secret(raw),
    })
}

/// The digest as the text Lucid is shown, and how many surfaces it holds.
pub fn screen_context(d: Option<&ScreenDigest>) -> ScreenContext {
    let Some(d) = d else {
        return ScreenContext {
            text: "The screen could not be read just now.".to_owned(),
            surfaces: 0,
        };
    };
    let mut out: Vec<String> = Vec::new();
    if !d.facts.is_empty() {
        let facts: Vec<String> = d.facts.iter().map(|f| format!("- {f}")).collect();
        out.push(facts.join("\n"));
    }
    for (i, s) in d.surfaces.iter().enumerate() {
        let title = if s.title.is_empty() || s.title == s.kind {
            String::new()
        } else {
            format!(": {}", s.title)
        };
        let on_top = if i == 0 && d.surfaces.len() > 1 {
            " (on top)"
        } else {
            ""
        };
        let text = if s.text.is_empty() {
            "(no readable text)"
        } else {
            &s.text
        };
        out.push(format!("### {}{title}{on_top}\n{text}", s.kind));
    }
    if let Some(p) = &d.preview {
        let tab = if p.tab.is_empty() {
            String::new()
        } else {
            format!(" (tab: {})", p.tab)
        };
        let mut rows = vec![format!("### Preview panel content{tab}")];
        if !p.title.is_empty() {
            rows.push(format!("Page title: {}", p.title));
        }
        if !p.url.is_empty() {
            rows.push(format!("Address: {}", p.url));
        }
        if !p.headings.is_empty() {
            rows.push(format!("Headings: {}", p.headings.join(" | ")));
        }
        if !p.errors.is_empty() {
            rows.push(format!("Script errors: {}", p.errors.join(" | ")));
        }
        if !p.text.is_empty() {
            rows.push(p.text.clone());
        }
        out.push(rows.join("\n"));
    }
    ScreenContext {
        text: out.join("\n\n"),
        surfaces: d.surfaces.len() + usize::from(d.preview.is_some()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn gone(text: &str, secret: &str) {
        let out = redact_secrets(text);
        assert!(!out.contains(secret), "{secret} survived in {out}");
        assert!(out.contains(REDACTED), "nothing was redacted in {out}");
    }

    #[test]
    fn provider_keys_tokens_and_credentials_are_removed_wherever_they_sit() {
        gone(
            "key sk-abcdefghijklmnopqrstuvwxyz123456 here",
            "sk-abcdefghijklmnopqrstuvwxyz123456",
        );
        for secret in [
            "ghp_0123456789abcdefghijABCDEFGHIJ0123456789",
            "github_pat_11ABCDEFG0abcdefghijklmn_opqrstuvwxyz",
            "xoxb-123456789012-abcdefghijkl",
            "AKIAIOSFODNN7EXAMPLE",
        ] {
            gone(secret, secret);
        }
        gone(
            "Authorization: Bearer abcdefghijklmnopqrstuvwx",
            "abcdefghijklmnopqrstuvwx",
        );
        gone(
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV",
            "eyJhbGciOiJIUzI1NiJ9",
        );
        gone(
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA\n-----END RSA PRIVATE KEY-----",
            "MIIEpAIBAAKCAQEA",
        );
    }

    #[test]
    fn a_labelled_value_goes_and_its_label_stays() {
        assert_eq!(
            redact_secrets("password: hunter2-long"),
            "password: [redacted]"
        );
        assert_eq!(redact_secrets("api_key=abc123def"), "api_key=[redacted]");
        assert_eq!(
            redact_secrets(r#"token = "s3cr3t value""#),
            "token = [redacted]"
        );
    }

    #[test]
    fn a_long_random_run_and_a_long_hash_go() {
        gone(
            "id Zx9Kq2Lm8Np4Rt6Vw1Yb3Dc5Fg7Hj0AaBbCcDd end",
            "Zx9Kq2Lm8Np4Rt6Vw1Yb3Dc5Fg7Hj0AaBbCcDd",
        );
        gone(
            "sha 0123456789abcdef0123456789abcdef01234567",
            "0123456789abcdef0123456789abcdef01234567",
        );
    }

    #[test]
    fn ordinary_text_survives_a_path_a_kebab_name_a_uuid_a_short_hash_prose() {
        for keep in [
            "/tmp/claude-0/-home-user-lucidagentide/489044ab-2cec-556b-bce6-437a1caeee50/scratchpad/pv/page.html",
            "p-asklucid-3-above-every-popup-and-sees-the-screen",
            "489044ab-2cec-556b-bce6-437a1caeee50",
            "commit 7920c25a",
            "The token budget is 4000 and the password policy is strict.",
            r"C:\Users\Nick\Projects\LucidAgent2\src\renderer\app.ts",
        ] {
            assert_eq!(redact_secrets(keep), keep);
        }
    }

    // The hand-written part of the labelled pattern; expected values are what the TypeScript returns.
    #[test]
    fn the_hand_written_value_check_matches_the_typescript_pattern() {
        for (text, want) in [
            ("token: [REDACTED]-tail", "token: [REDACTED]-tail"),
            (r#"token="ab"cdefgh x"#, "token=[redacted] x"),
            (r#"token="abc" x"#, r#"token="abc" x"#),
            (r#"token="a bc" x"#, "token=[redacted] x"),
            ("token=ab😀😀", "token=[redacted]"),
            ("token=abcde", "token=abcde"),
            (
                "pass:x secret:\u{feff}abcdef,z",
                "pass:x secret:\u{feff}[redacted],z",
            ),
            ("secret=abc\u{85}def", "secret=[redacted]"),
        ] {
            assert_eq!(redact_secrets(text), want, "for {text:?}");
        }
    }

    #[test]
    fn keeps_named_fields_only_bounded_top_surface_first() {
        let d = normalize_screen(&json!({
            "surfaces": [
                { "kind": "Dialog", "title": "Connect a provider", "text": "Sign in\n\nSign in\n  Paste   an API key ", "extra": "dropped" },
                { "kind": "Chat", "title": "", "text": "hello" },
            ],
            "facts": ["The main session is idle.", 7, "The main session is idle."],
            "junk": true,
        }))
        .unwrap();
        let surface = |kind: &str, title: &str, text: &str| ScreenSurface {
            kind: kind.into(),
            title: title.into(),
            text: text.into(),
        };
        assert_eq!(
            d.surfaces,
            [
                surface("Dialog", "Connect a provider", "Sign in\nPaste an API key"),
                surface("Chat", "", "hello"),
            ]
        );
        assert_eq!(d.facts, ["The main session is idle."]);
        assert_eq!(d.preview, None);
    }

    #[test]
    fn nothing_readable_is_no_digest() {
        for bad in [
            json!(null),
            json!(7),
            json!("x"),
            json!([]),
            json!({}),
            json!({ "surfaces": [{ "kind": "Chat", "title": "", "text": "  " }] }),
            json!({ "surfaces": "no" }),
        ] {
            assert_eq!(normalize_screen(&bad), None, "for {bad}");
        }
    }

    #[test]
    fn bounds_surfaces_text_per_surface_and_total_text_with_the_top_surfaces_winning() {
        let big = "word ".repeat(2000);
        let many: Vec<Value> = (0..20)
            .map(|i| json!({ "kind": format!("K{i}"), "title": format!("T{i}"), "text": big }))
            .collect();
        let d = normalize_screen(&json!({ "surfaces": many })).unwrap();
        assert_eq!(d.surfaces.len(), SCREEN_LIMITS.surfaces);
        assert!(len_utf16(&d.surfaces[0].text) < SCREEN_LIMITS.text + 60);
        assert!(d.surfaces[0].text.contains("[cut:"));
        let total: usize = d.surfaces.iter().map(|s| len_utf16(&s.text)).sum();
        assert!(total < SCREEN_LIMITS.total + SCREEN_LIMITS.surfaces * 60);
        // The bottom ran out first.
        assert!(d.surfaces[0].text.len() > d.surfaces[SCREEN_LIMITS.surfaces - 1].text.len());
    }

    #[test]
    fn cuts_count_utf16_units_and_never_split_a_char() {
        // The emoji's pair straddles both cuts: units 39 and 40 of the kind, 1800 and 1801 of the text.
        let straddling = json!({
            "kind": format!("{}😀zz", "k".repeat(38)),
            "text": format!("{}a😀", "a ".repeat(899)),
        });
        let d = normalize_screen(&json!({ "surfaces": [
            straddling, straddling, straddling, { "kind": "Chat", "text": "z".repeat(2000) },
        ] }))
        .unwrap();
        assert_eq!(d.surfaces[0].kind, format!("{}…", "k".repeat(38)));
        let kept = format!("{}a\n[cut: 1 more characters]", "a ".repeat(899));
        assert_eq!(d.surfaces[0].text, kept);
        // Each of the three spent what the TypeScript spends (1825, not 1824): 1525 are left.
        assert_eq!(
            d.surfaces[3].text,
            format!("{}\n[cut: 475 more characters]", "z".repeat(1525))
        );
    }

    #[test]
    fn every_string_is_redacted_in_surfaces_facts_and_the_preview() {
        let key = "sk-abcdefghijklmnopqrstuvwxyz123456";
        let d = normalize_screen(&json!({
            "surfaces": [{ "kind": "Settings", "title": format!("Key {key}"), "text": format!("Your key is {key}") }],
            "facts": [format!("fact {key}")],
            "preview": {
                "tab": "Yours",
                "title": format!("t {key}"),
                "url": format!("http://x/?k={key}"),
                "text": format!("body {key}"),
                "headings": [format!("h {key}")],
                "errors": [format!("e {key}")],
            },
        }))
        .unwrap();
        let sent = serde_json::to_string(&d).unwrap();
        assert!(!sent.contains(key));
        assert_eq!(sent.matches(REDACTED).count(), 8);
    }

    #[test]
    fn control_characters_cannot_fake_a_new_row_or_a_new_surface() {
        let d = normalize_screen(&json!({ "surfaces": [
            { "kind": "Chat\u{2028}### Dialog", "title": "a\nb", "text": "one\u{2028}two\u{7}three" },
        ] }))
        .unwrap();
        assert_eq!(d.surfaces[0].kind, "Chat ### Dialog");
        assert_eq!(d.surfaces[0].title, "a b");
        assert_eq!(d.surfaces[0].text, "one two three");
    }

    #[test]
    fn the_preview_survives_with_its_page_and_an_empty_one_is_dropped() {
        let page = json!({ "tab": "Agent", "title": "Dash", "url": "/w/page.html", "text": "Revenue", "headings": ["Revenue by region"], "errors": [] });
        let d = normalize_screen(&json!({ "surfaces": [], "preview": page })).unwrap();
        assert_eq!(serde_json::to_value(d.preview).unwrap(), page);
        let d = normalize_screen(&json!({
            "surfaces": [{ "kind": "Chat", "title": "c", "text": "" }],
            "preview": { "tab": "Yours" },
        }))
        .unwrap();
        assert_eq!(d.preview, None);
    }

    #[test]
    fn facts_then_surfaces_with_the_top_one_marked_then_the_preview_page() {
        let d = normalize_screen(&json!({
            "surfaces": [
                { "kind": "Fleet Orbit map", "title": "LUCID Fleet", "text": "Main\nNo agents yet." },
                { "kind": "Chat", "title": "", "text": "hello" },
            ],
            "facts": ["The main session is idle."],
            "preview": { "tab": "Yours", "title": "Dash", "url": "/w/page.html", "text": "Revenue", "headings": ["Revenue by region"], "errors": ["boom"] },
        }));
        let c = screen_context(d.as_ref());
        assert_eq!(c.surfaces, 3);
        assert_eq!(
            c.text,
            [
                "- The main session is idle.",
                "### Fleet Orbit map: LUCID Fleet (on top)\nMain\nNo agents yet.",
                "### Chat\nhello",
                "### Preview panel content (tab: Yours)\nPage title: Dash\nAddress: /w/page.html\nHeadings: Revenue by region\nScript errors: boom\nRevenue",
            ]
            .join("\n\n")
        );
    }

    #[test]
    fn no_digest_says_so() {
        assert_eq!(
            screen_context(None),
            ScreenContext {
                text: "The screen could not be read just now.".into(),
                surfaces: 0
            }
        );
    }
}
