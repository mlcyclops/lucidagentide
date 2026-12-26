// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engine side of the Visualize artifact popup: shape check, fail-closed scan gate, store, frame shell.

use crate::js;
use std::collections::VecDeque;
use std::fmt::Write as _;

/// The frame policy; base-uri and form-action closed.
pub const VIZ_ARTIFACT_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";
/// The only sandbox token either frame gets.
pub const VIZ_ARTIFACT_SANDBOX: &str = "allow-scripts";
/// Largest artifact accepted, in characters.
pub const VIZ_ARTIFACT_MAX_CHARS: usize = 256_000;
/// A held artifact is served this long after it passed.
pub const VIZ_ARTIFACT_TTL_MS: u64 = 30 * 60_000;
/// Artifacts kept before the oldest is dropped.
pub const VIZ_ARTIFACT_KEEP: usize = 24;

/// What the scanner said about an artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactScanVerdict {
    /// Whether the artifact is refused.
    pub block: bool,
    /// Why it was refused; empty when allowed.
    pub reason: String,
}

/// Gate outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum VizArtifactGate {
    /// Artifact allowed.
    Ok,
    /// Artifact refused.
    Blocked {
        /// Why it was refused.
        reason: String,
    },
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn looks_like_html(html: &str) -> bool {
    const TAGS: [&str; 7] = ["html", "body", "script", "canvas", "div", "button", "svg"];
    html.match_indices('<').any(|(i, _)| {
        let rest = &html[i + 1..];
        TAGS.iter().any(|t| {
            rest.get(..t.len())
                .is_some_and(|h| h.eq_ignore_ascii_case(t))
                && rest[t.len()..].chars().next().is_none_or(|c| !is_word(c))
        })
    })
}

/// Why `html` cannot be scanned as an artifact (`None` input is a non-string), or `None` when fine.
pub fn artifact_shape_problem(html: Option<&str>) -> Option<String> {
    let Some(html) = html.filter(|h| !js::trim(h).is_empty()) else {
        return Some("the build produced no HTML file".to_string());
    };
    if html.encode_utf16().count() > VIZ_ARTIFACT_MAX_CHARS {
        return Some(format!(
            "the file is over the {} KB limit for a mini game",
            VIZ_ARTIFACT_MAX_CHARS / 1000
        ));
    }
    if !looks_like_html(html) {
        return Some("the file does not look like an HTML document".to_string());
    }
    None
}

/// Shape, then the scan. `Err` is a scan that threw, `Ok(None)` one that gave no verdict; both block.
pub fn gate_viz_artifact(
    html: Option<&str>,
    scan: impl FnOnce(&str) -> Result<Option<ArtifactScanVerdict>, ()>,
) -> VizArtifactGate {
    if let Some(reason) = artifact_shape_problem(html) {
        return VizArtifactGate::Blocked { reason };
    }
    let blocked = |reason: &str| VizArtifactGate::Blocked {
        reason: reason.to_string(),
    };
    // The shape check passed, so `html` is Some.
    let Some(html) = html else {
        return blocked("the build produced no HTML file");
    };
    match scan(html) {
        Err(()) => blocked("fail-closed: the security scan could not run"),
        Ok(None) => blocked("fail-closed: the security scan gave no valid verdict"),
        Ok(Some(v)) if v.block => VizArtifactGate::Blocked {
            reason: if v.reason.is_empty() {
                "the security scan blocked it".to_string()
            } else {
                format!("the security scan blocked it: {}", v.reason)
            },
        },
        Ok(Some(_)) => VizArtifactGate::Ok,
    }
}

/// Passed artifacts by unguessable id, for `VIZ_ARTIFACT_TTL_MS`; the oldest goes past `VIZ_ARTIFACT_KEEP`.
pub struct VizArtifactStore {
    items: VecDeque<(String, String, u64)>,
    now: Box<dyn Fn() -> u64>,
    mint_id: Box<dyn Fn() -> String>,
}

impl std::fmt::Debug for VizArtifactStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VizArtifactStore")
            .field("len", &self.items.len())
            .finish_non_exhaustive()
    }
}

fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("the OS random source is unavailable");
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h = b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    });
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

impl VizArtifactStore {
    /// A store with an injected clock (ms) and id source.
    pub fn new(now: Box<dyn Fn() -> u64>, mint_id: Box<dyn Fn() -> String>) -> Self {
        Self {
            items: VecDeque::new(),
            now,
            mint_id,
        }
    }

    /// Milliseconds since the epoch and random UUID v4 ids.
    pub fn with_system_clock() -> Self {
        let now = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        };
        Self::new(Box::new(now), Box::new(uuid_v4))
    }

    /// Store `html`; returns its id.
    pub fn put(&mut self, html: &str) -> String {
        self.sweep();
        while self.items.len() >= VIZ_ARTIFACT_KEEP {
            self.items.pop_front();
        }
        let id = (self.mint_id)();
        let at = (self.now)();
        // A Map keeps the original position when a key is set again.
        match self.items.iter_mut().find(|i| i.0 == id) {
            Some(item) => (item.1, item.2) = (html.to_string(), at),
            None => self.items.push_back((id.clone(), html.to_string(), at)),
        }
        id
    }

    /// Fetch an artifact by id, if still stored.
    pub fn get(&mut self, id: &str) -> Option<String> {
        self.sweep();
        self.items.iter().find(|i| i.0 == id).map(|i| i.1.clone())
    }

    /// Remove an artifact; true if it existed.
    pub fn drop_id(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.0 != id);
        self.items.len() != before
    }

    fn sweep(&mut self) {
        let cut = i128::from((self.now)()) - i128::from(VIZ_ARTIFACT_TTL_MS);
        self.items.retain(|i| i128::from(i.2) >= cut);
    }
}

/// The served shell: the artifact in a sandboxed srcdoc child, attribute-escaped.
pub fn artifact_frame_doc(html: &str) -> String {
    let srcdoc = html
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Untrusted artifact</title>\
<style>html,body{{margin:0;height:100%;background:#fff}}iframe{{display:block;border:0;width:100%;height:100%}}</style></head>\
<body><iframe sandbox=\"{VIZ_ARTIFACT_SANDBOX}\" referrerpolicy=\"no-referrer\" title=\"Untrusted artifact\" srcdoc=\"{srcdoc}\"></iframe></body></html>"
    )
}

/// The answer for an id that is gone.
pub const ARTIFACT_GONE_DOC: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Artifact gone</title></head><body><p>This artifact is no longer available.</p></body></html>";

/// Headers for both answers, in source order.
pub fn artifact_frame_headers() -> Vec<(&'static str, &'static str)> {
    vec![
        ("content-type", "text/html; charset=utf-8"),
        ("cache-control", "no-store"),
        ("content-security-policy", VIZ_ARTIFACT_CSP),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ]
}
