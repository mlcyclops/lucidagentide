//! Parse an agent-supplied key combo ("Control+a", "Escape") into an Electron keyCode plus modifiers.
//! Fail-closed on unknown names.

use crate::support::js_trim;

/// A modifier held while the key is pressed, as Electron's `sendInputEvent` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum KeyModifier {
    /// Ctrl (aliases `ctrl`, `control`).
    Control,
    /// Alt (aliases `alt`, `option`).
    Alt,
    /// Shift.
    Shift,
    /// Cmd on macOS, the Windows key elsewhere (aliases `meta`, `cmd`, `command`, `super`, `win`).
    Meta,
}

impl KeyModifier {
    /// The lowercase Electron modifier name (`"control"`, `"alt"`, `"shift"`, `"meta"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Alt => "alt",
            Self::Shift => "shift",
            Self::Meta => "meta",
        }
    }
}

/// A parsed combo ready for Electron input events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyCombo {
    /// Electron `keyCode`: a canonical named key (`"Escape"`), `F1`..`F24`, or the single character given.
    pub key_code: String,
    /// Deduplicated modifiers in Control, Alt, Shift, Meta order.
    pub modifiers: Vec<KeyModifier>,
}

const MODIFIER_ORDER: [KeyModifier; 4] = [
    KeyModifier::Control,
    KeyModifier::Alt,
    KeyModifier::Shift,
    KeyModifier::Meta,
];

fn modifier_alias(lower: &str) -> Option<KeyModifier> {
    Some(match lower {
        "ctrl" | "control" => KeyModifier::Control,
        "alt" | "option" => KeyModifier::Alt,
        "shift" => KeyModifier::Shift,
        "meta" | "cmd" | "command" | "super" | "win" => KeyModifier::Meta,
        _ => return None,
    })
}

fn named_key(lower: &str) -> Option<&'static str> {
    Some(match lower {
        "escape" | "esc" => "Escape",
        "enter" | "return" => "Return",
        "tab" => "Tab",
        "space" | "spacebar" => "Space",
        "backspace" => "Backspace",
        "delete" | "del" => "Delete",
        "insert" | "ins" => "Insert",
        "up" | "arrowup" => "Up",
        "down" | "arrowdown" => "Down",
        "left" | "arrowleft" => "Left",
        "right" | "arrowright" => "Right",
        "home" => "Home",
        "end" => "End",
        "pageup" | "pgup" => "PageUp",
        "pagedown" | "pgdn" => "PageDown",
        _ => return None,
    })
}

const CANONICAL_KEYS: [&str; 15] = [
    "Backspace",
    "Delete",
    "Down",
    "End",
    "Escape",
    "Home",
    "Insert",
    "Left",
    "PageDown",
    "PageUp",
    "Return",
    "Right",
    "Space",
    "Tab",
    "Up",
];

/// The key names quoted in the unknown-key error: canonical names, then the F-key and character forms.
pub fn supported_key_names() -> Vec<String> {
    let mut v: Vec<String> = CANONICAL_KEYS.iter().copied().map(String::from).collect();
    v.push("F1 to F24".into());
    v.push("any single character".into());
    v
}

/// Parse a combo such as `"Control+a"`, `"Shift+Tab"` or `"Escape"`; a trailing `+` is the plus key itself.
///
/// # Errors
///
/// Returns the TS `{ error }` message when the input is empty, longer than 60 UTF-16 units,
/// has no key, or names an unknown modifier or key (fail-closed).
pub fn parse_key_combo(input: &str) -> Result<KeyCombo, String> {
    let raw = js_trim(input);
    if raw.is_empty() {
        return Err(
            "no key combo given (examples: \"Escape\", \"Control+a\", \"Shift+Tab\")".into(),
        );
    }
    // JS length counts UTF-16 code units.
    if raw.encode_utf16().count() > 60 {
        return Err("key combo is too long to be a real combo".into());
    }
    let parts: Vec<&str> = match raw.strip_suffix('+') {
        Some(head) => head.split('+').chain(std::iter::once("+")).collect(),
        None => raw.split('+').collect(),
    };
    let tokens: Vec<&str> = parts
        .iter()
        .map(|p| js_trim(p))
        .filter(|p| !p.is_empty())
        .collect();
    let Some((key_token, mod_tokens)) = tokens.split_last() else {
        return Err(format!("\"{raw}\" has no key in it"));
    };

    let mut modifiers: Vec<KeyModifier> = Vec::new();
    for m in mod_tokens {
        let Some(norm) = modifier_alias(&m.to_lowercase()) else {
            return Err(format!(
                "unknown modifier \"{m}\" (use Control, Alt, Shift, or Meta)"
            ));
        };
        if !modifiers.contains(&norm) {
            modifiers.push(norm);
        }
    }

    let Some(key_code) = normalize_key(key_token) else {
        return Err(format!(
            "unknown key \"{key_token}\" (supported: {})",
            supported_key_names().join(", ")
        ));
    };
    let modifiers = MODIFIER_ORDER
        .iter()
        .copied()
        .filter(|m| modifiers.contains(m))
        .collect();
    Ok(KeyCombo {
        key_code,
        modifiers,
    })
}

fn normalize_key(token: &str) -> Option<String> {
    if let Some(n) = named_key(&token.to_lowercase()) {
        return Some(n.to_string());
    }
    // F1 to F24, case-insensitive, no zero padding.
    let b = token.as_bytes();
    if b.len() >= 2 && (b[0] == b'f' || b[0] == b'F') && b[1..].iter().all(u8::is_ascii_digit) {
        let digits = &token[1..];
        if !digits.starts_with('0')
            && let Ok(n) = digits.parse::<u8>()
            && (1..=24).contains(&n)
        {
            return Some(format!("F{n}"));
        }
    }
    let mut it = token.chars();
    match (it.next(), it.next()) {
        (Some(c), None) if c >= ' ' => Some(token.to_string()),
        _ => None,
    }
}
