//! Share-link minting and parsing: `<roomId>.<base64url(key [|| writeToken])>` plus its relay,
//! browser and PWA wrappers.

use crate::support::{atob, js_trim};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use std::fmt;

pub const ROOM_KEY_BYTES: usize = 32;
pub const WRITE_TOKEN_BYTES: usize = 16;

/// Display text equals the TS `Error.message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkError(pub String);

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LinkError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedShareLink {
    pub room_id: String,
    pub key: Vec<u8>,
    pub write_token: Option<Vec<u8>>,
    pub relay: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayBases {
    pub ws_base: String,
    pub http_base: String,
    pub pwa_base: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomLinks {
    pub full_link: String,
    pub view_link: String,
    pub browser_link: String,
    pub browser_view_link: String,
}

fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    atob(&s.replace('-', "+").replace('_', "/"))
}

fn trim_slashes(s: &str) -> &str {
    s.trim_end_matches('/')
}

/// A fresh, URL-safe room id (16 random bytes, base64url).
pub fn generate_room_id() -> String {
    let mut raw = [0u8; 16];
    if getrandom::getrandom(&mut raw).is_err() {
        // Unreachable on supported platforms; never yield a predictable all-zero id silently.
        panic!("operating system random source unavailable");
    }
    b64url(&raw)
}

pub fn format_share_link(
    room_id: &str,
    key: &[u8],
    write_token: Option<&[u8]>,
) -> Result<String, LinkError> {
    if key.len() != ROOM_KEY_BYTES {
        return Err(LinkError(format!("key must be {ROOM_KEY_BYTES} bytes")));
    }
    if let Some(t) = write_token
        && t.len() != WRITE_TOKEN_BYTES
    {
        return Err(LinkError(format!(
            "write token must be {WRITE_TOKEN_BYTES} bytes"
        )));
    }
    let mut secret = key.to_vec();
    if let Some(t) = write_token {
        secret.extend_from_slice(t);
    }
    Ok(format!("{room_id}.{}", b64url(&secret)))
}

pub fn format_browser_link(relay_http_base: &str, bare_link: &str) -> String {
    format!("{}/#{bare_link}", trim_slashes(relay_http_base))
}

pub fn format_relay_link(
    relay_ws_base: &str,
    room_id: &str,
    key: &[u8],
    write_token: Option<&[u8]>,
) -> Result<String, LinkError> {
    Ok(format!(
        "{}/r/{}",
        trim_slashes(relay_ws_base),
        format_share_link(room_id, key, write_token)?
    ))
}

pub fn format_pwa_link(
    pwa_base: &str,
    room_id: &str,
    key: &[u8],
    write_token: Option<&[u8]>,
) -> Result<String, LinkError> {
    Ok(format!(
        "{}/#{}",
        trim_slashes(pwa_base),
        format_share_link(room_id, key, write_token)?
    ))
}

fn http_to_ws(u: &str) -> String {
    let lower = u.to_ascii_lowercase();
    if lower.starts_with("https:") {
        format!("wss:{}", &u[6..])
    } else if lower.starts_with("http:") {
        format!("ws:{}", &u[5..])
    } else {
        u.to_string()
    }
}

pub fn mint_room_links(
    relay: &RelayBases,
    room_id: &str,
    key: &[u8],
    write_token: &[u8],
    allow_edit: bool,
) -> Result<RoomLinks, LinkError> {
    let pwa = relay.pwa_base.as_deref().filter(|p| !p.is_empty());
    let browser_view_link = match pwa {
        Some(p) => format_pwa_link(p, room_id, key, None)?,
        None => format_browser_link(&relay.http_base, &format_share_link(room_id, key, None)?),
    };
    let browser_link = match pwa {
        Some(p) if allow_edit => format_pwa_link(p, room_id, key, Some(write_token))?,
        _ => browser_view_link.clone(),
    };
    Ok(RoomLinks {
        full_link: format_relay_link(&relay.ws_base, room_id, key, Some(write_token))?,
        view_link: format_relay_link(&relay.ws_base, room_id, key, None)?,
        browser_link,
        browser_view_link,
    })
}

/// Parse any of the three forms. Fail-closed: a malformed or wrong-size link never yields a result.
pub fn parse_share_link(input: &str) -> Result<ParsedShareLink, LinkError> {
    let mut s = js_trim(input);
    if s.is_empty() {
        return Err(LinkError("empty link".into()));
    }
    let mut relay: Option<String> = None;
    if let Some(hash) = s.find('#') {
        let before = trim_slashes(js_trim(&s[..hash]));
        if !before.is_empty() {
            relay = Some(http_to_ws(before));
        }
        s = &s[hash + 1..];
    } else if let Some(idx) = s.rfind("/r/") {
        let before = trim_slashes(js_trim(&s[..idx]));
        if !before.is_empty() {
            relay = Some(before.to_string());
        }
        s = &s[idx + 3..];
    }
    let s = js_trim(s);

    match s.find('.') {
        Some(dot) if dot > 0 && dot != s.len() - 1 => {
            let room_id = s[..dot].to_string();
            let secret = b64url_decode(&s[dot + 1..]).ok_or_else(|| {
                LinkError("The string to be decoded is not correctly encoded.".into())
            })?;
            match secret.len() {
                ROOM_KEY_BYTES => Ok(ParsedShareLink {
                    room_id,
                    key: secret,
                    write_token: None,
                    relay,
                }),
                n if n == ROOM_KEY_BYTES + WRITE_TOKEN_BYTES => Ok(ParsedShareLink {
                    room_id,
                    key: secret[..ROOM_KEY_BYTES].to_vec(),
                    write_token: Some(secret[ROOM_KEY_BYTES..].to_vec()),
                    relay,
                }),
                n => Err(LinkError(format!(
                    "secret must be {ROOM_KEY_BYTES} (view) or {} (full) bytes, got {n}",
                    ROOM_KEY_BYTES + WRITE_TOKEN_BYTES
                ))),
            }
        }
        _ => Err(LinkError("link must be roomId.secret".into())),
    }
}
