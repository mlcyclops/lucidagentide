// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Windows Group Policy channel of `desktop/managed_config.ts` (ADR-0068, ADR-0844): how the key is asked for, and
//! how `reg query` output reads as a policy.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use super::rules::{Members, conform, member, set};
use super::{ManagedConfig, parse_policy};
use crate::json::Value;
use crate::jsutil::{WS_CLASS, js_trim};

/// The Group Policy key.
pub const GPO_KEY: &str = r"HKLM\Software\Policies\LucidAgentIDE";
/// The last line of the PowerShell query when the key is there.
pub(super) const PS_PRESENT: &str = "LUCID-POLICY present";

/// What the Group Policy registry said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new answer must be handled")]
pub enum GroupPolicy {
    /// No policy key, or not Windows.
    #[default]
    Absent,
    /// The text of `reg query <key> /s`.
    Text(String),
    /// No clean answer.
    Unusable,
}

/// Lines as JavaScript splits them. A `\r\n` gives an empty line more, which no reader counts.
pub(super) fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\n', '\r', '\u{2028}', '\u{2029}'])
}

pub(super) fn starts_with_ignore_case(line: &str, prefix: &str) -> bool {
    line.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

// ---- the values ---------------------------------------------------------------------------------

/// One value in `reg query` output.
pub(super) struct RegistryValue<'a> {
    /// In lower case: Windows does not distinguish the case of value names.
    pub(super) name: String,
    pub(super) kind: &'a str,
    pub(super) text: &'a str,
    /// False when it holds a line break.
    whole: bool,
    /// Stands in the policy key itself, not in a key below it.
    own: bool,
}

impl RegistryValue<'_> {
    fn is_text(&self) -> bool {
        self.whole && matches!(self.kind, "REG_SZ" | "REG_MULTI_SZ" | "REG_EXPAND_SZ")
    }
}

/// The values in `reg query` output. A line that is no value, no key name and not empty belongs to the value before
/// it, which is then not `whole`.
pub(super) fn registry_values(output: &str) -> Vec<RegistryValue<'_>> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            "^[{WS_CLASS}]+(.+?)[{WS_CLASS}]{{4,}}(REG_[A-Za-z0-9_]+)(?:[{WS_CLASS}]{{4,}}(.*))?$"
        ))
        .expect("constant pattern")
    });
    let mut out: Vec<RegistryValue<'_>> = Vec::new();
    let mut open = false;
    let mut own = true;
    for line in lines(output) {
        if let Some(c) = LINE.captures(line) {
            let group = |i| c.get(i).map_or("", |m| m.as_str());
            out.push(RegistryValue {
                name: js_trim(group(1)).to_lowercase(),
                kind: group(2),
                text: js_trim(group(3)),
                whole: true,
                own,
            });
            open = true;
        } else if starts_with_ignore_case(line, "HKEY_") {
            open = false;
            own = is_policy_key(line);
        } else if open
            && !js_trim(line).is_empty()
            && line != PS_PRESENT
            && let Some(last) = out.last_mut()
        {
            last.whole = false;
        }
    }
    out
}

fn is_policy_key(line: &str) -> bool {
    let key = r"HKEY_LOCAL_MACHINE\Software\Policies\LucidAgentIDE";
    js_trim(line).eq_ignore_ascii_case(key)
}

/// Is there a line under the policy key that is neither empty, a key name nor a value? Text after a value belongs to
/// that value, unless it looks like another one.
fn has_unread_line(output: &str) -> bool {
    static VALUE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!("[{WS_CLASS}]REG_[A-Z_]+(?:[{WS_CLASS}]|$)")).expect("constant pattern")
    });
    // `None`: not under the policy key. Else whether a value came before.
    let mut under: Option<bool> = None;
    for line in lines(output) {
        if starts_with_ignore_case(line, "HKEY_") {
            under = is_policy_key(line).then_some(false);
        } else if js_trim(line).is_empty() || line == PS_PRESENT {
        } else if !registry_values(line).is_empty() {
            under = under.map(|_| true);
        } else if under == Some(false) || (under == Some(true) && VALUE.is_match(line)) {
            return true;
        }
    }
    false
}

/// Why `reg query` output cannot be used, with what follows the name of the key there, or `None`.
pub(super) fn problem(output: &str) -> Option<(&'static str, String)> {
    if has_unread_line(output) {
        return Some(("", "a line under its key cannot be read".to_owned()));
    }
    json_problem(output).map(|reason| (r"\Json", reason))
}

/// Why a `Json` value in `reg query` output cannot be used, or `None`. One that is there and empty cannot.
fn json_problem(output: &str) -> Option<String> {
    registry_values(output)
        .iter()
        .filter(|v| v.own && v.name == "json")
        .find_map(|v| {
            if v.whole {
                parse_policy(v.text).err()
            } else {
                Some("it holds a line break".to_owned())
            }
        })
}

/// True when `reg query` output carries a `Json` value that is not a usable JSON object.
pub fn registry_json_damaged(output: &str) -> bool {
    json_problem(output).is_some()
}

/// The last value of each name. A flat value that is not what its setting needs is handed on as text (or a list of
/// empty text), which [`conform`] turns into the setting's strictest value.
struct Values<'a>(HashMap<String, RegistryValue<'a>>);

/// Stands for a value of the wrong type.
fn wrong() -> Value {
    Value::String("?".to_owned())
}

impl<'a> Values<'a> {
    fn get(&self, name: &str) -> Option<&RegistryValue<'a>> {
        self.0.get(&name.to_ascii_lowercase())
    }

    /// The value's text, absent when it is empty.
    fn text(&self, name: &str) -> Option<Value> {
        let v = self.get(name)?;
        if v.whole && !v.text.is_empty() {
            Some(Value::String(v.text.to_owned()))
        } else {
            (!v.is_text()).then(wrong)
        }
    }

    /// Free text that restricts nothing: absent unless the value is text.
    fn label(&self, name: &str) -> Option<Value> {
        self.get(name)
            .filter(|v| v.is_text() && !v.text.is_empty())
            .map(|v| Value::String(v.text.to_owned()))
    }

    /// A number (`0x1`), or one written as text (`1`); any nonzero is true.
    fn flag(&self, name: &str) -> Option<Value> {
        let text = self.text(name)?;
        let kind = self.get(name)?.kind;
        let digits = text.as_str().and_then(|t| match hex_digits(t) {
            Some(hex) => Some(hex),
            None => (!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())).then_some(t),
        });
        Some(match digits {
            Some(digits)
                if matches!(
                    kind,
                    "REG_DWORD" | "REG_QWORD" | "REG_SZ" | "REG_MULTI_SZ" | "REG_EXPAND_SZ"
                ) =>
            {
                Value::Bool(digits.bytes().any(|b| b != b'0'))
            }
            _ => wrong(),
        })
    }

    /// A number, only in the `0x...` form.
    fn number(&self, name: &str) -> Option<Value> {
        let text = self.text(name)?;
        let number = text.as_str().and_then(hex_digits).map(|digits| {
            Value::Number(
                digits
                    .chars()
                    .filter_map(|c| c.to_digit(16))
                    .fold(0.0, |n, d| n * 16.0 + f64::from(d)),
            )
        });
        Some(number.unwrap_or(text))
    }

    /// `REG_MULTI_SZ` (printed with `\0` between entries) or a comma or semicolon separated `REG_SZ`. Separators only
    /// are not an empty list.
    fn list(&self, name: &str) -> Option<Value> {
        let v = self.get(name)?;
        let one = |s: &str| Value::String(s.to_owned());
        if !v.is_text() {
            return Some(Value::Array(vec![one("")]));
        }
        if v.text.is_empty() {
            return None;
        }
        let parts: Vec<&str> = if v.text.contains("\\0") {
            v.text.split("\\0").collect()
        } else {
            v.text.split([',', ';']).collect()
        };
        let mut parts: Vec<Value> = parts
            .into_iter()
            .map(js_trim)
            .filter(|s| !s.is_empty())
            .map(one)
            .collect();
        if parts.is_empty() {
            parts.push(one(""));
        }
        Some(Value::Array(parts))
    }

    /// Copies each named value into the section at `path` of `cfg`, and writes the section only when it holds something.
    fn overlay(&self, cfg: &mut Members, path: &[&str], settings: &[(&str, &str, Read<'a>)]) {
        let Some((key, rest)) = path.split_first() else {
            for (setting, name, read) in settings {
                if let Some(v) = read(self, name) {
                    set(cfg, setting, v);
                }
            }
            return;
        };
        let mut section = match member(cfg, key) {
            Some(Value::Object(m)) => m.clone(),
            _ => Members::new(),
        };
        self.overlay(&mut section, rest, settings);
        if !section.is_empty() {
            set(cfg, key, Value::Object(section));
        }
    }
}

type Read<'a> = fn(&Values<'a>, &str) -> Option<Value>;

/// The digits of `0x...`, when all of the text is that.
fn hex_digits(text: &str) -> Option<&str> {
    text.strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Parses `reg query <key> /s` output into a policy: a `Json` value is the base and the known flat values overlay it.
/// Unknown values and the values of keys below the policy key are ignored; output without a policy value is `None`. A `Json` value that cannot be used is
/// [`registry_json_damaged`]'s to report.
pub fn parse_registry_policy(output: &str) -> Option<ManagedConfig> {
    let v = Values(
        registry_values(output)
            .into_iter()
            .filter(|v| v.own)
            .map(|v| (v.name.clone(), v))
            .collect(),
    );
    let base = v
        .text("Json")
        .and_then(|json| parse_policy(json.as_str()?).ok())
        .map(|c| c.0);
    let is_policy = base.is_some();
    let mut cfg = base.unwrap_or_default();

    v.overlay(
        &mut cfg,
        &[],
        &[
            ("orgName", "OrgName", Values::label),
            ("asksageOnly", "AsksageOnly", Values::flag),
            ("updateChannel", "UpdateChannel", Values::text),
            ("updateFeedUrl", "UpdateFeedUrl", Values::label),
            ("workspaceRoots", "WorkspaceRoots", Values::list),
            ("browserRelay", "BrowserRelay", Values::text),
            (
                "browserRelayExtensionDir",
                "BrowserRelayExtensionDir",
                Values::label,
            ),
        ],
    );
    overlay_security(&mut cfg, &v);
    v.overlay(
        &mut cfg,
        &["models"],
        &[
            ("asksageOnly", "ModelsAsksageOnly", Values::flag),
            ("allowed", "ModelsAllowed", Values::list),
            ("denied", "ModelsDenied", Values::list),
            ("lock", "ModelsLock", Values::flag),
        ],
    );
    v.overlay(
        &mut cfg,
        &["features"],
        &[("agentNames", "NotificationAgentNames", Values::flag)],
    );
    v.overlay(
        &mut cfg,
        &["collab"],
        &[
            ("allowServe", "CollabAllowServe", Values::flag),
            ("allowedBinds", "CollabAllowedBinds", Values::list),
            ("allowedRelays", "CollabAllowedRelays", Values::list),
            ("lock", "CollabLock", Values::flag),
        ],
    );
    v.overlay(
        &mut cfg,
        &["logging"],
        &[
            ("enabled", "LoggingEnabled", Values::flag),
            ("sink", "LoggingSink", Values::text),
            ("endpoint", "LoggingEndpoint", Values::label),
            ("format", "LoggingFormat", Values::text),
        ],
    );
    (is_policy || !cfg.is_empty()).then(|| ManagedConfig(conform(cfg)))
}

fn overlay_security(cfg: &mut Members, v: &Values<'_>) {
    v.overlay(
        cfg,
        &["security", "exec"],
        &[
            ("maxAutoTier", "ExecMaxAutoTier", Values::text),
            ("disableDangerMode", "ExecDisableDangerMode", Values::flag),
            ("lock", "ExecLock", Values::flag),
            ("denylist", "ExecDenylist", Values::list),
            ("requireIsolation", "ExecRequireIsolation", Values::flag),
        ],
    );
    v.overlay(
        cfg,
        &["security", "egress"],
        &[
            ("allowedHosts", "EgressAllowedHosts", Values::list),
            ("deniedHosts", "EgressDeniedHosts", Values::list),
            ("disableDangerMode", "EgressDisableDangerMode", Values::flag),
            ("lock", "EgressLock", Values::flag),
        ],
    );
    v.overlay(
        cfg,
        &["security", "loop"],
        &[
            ("maxAutoTier", "LoopMaxAutoTier", Values::text),
            ("lock", "LoopLock", Values::flag),
        ],
    );
    v.overlay(
        cfg,
        &["security", "sandbox"],
        &[
            ("allowUserOff", "SandboxAllowUserOff", Values::flag),
            ("readFolders", "SandboxReadFolders", Values::list),
            ("readWriteFolders", "SandboxReadWriteFolders", Values::list),
            ("lockUserFolders", "SandboxLockFolders", Values::flag),
        ],
    );
    v.overlay(
        cfg,
        &["security", "crypto"],
        &[("requireFips", "CryptoRequireFips", Values::flag)],
    );
    v.overlay(
        cfg,
        &["security", "attachments"],
        &[
            ("enabled", "AttachmentsEnabled", Values::flag),
            ("maxFiles", "AttachmentsMaxFiles", Values::number),
            ("maxBytes", "AttachmentsMaxBytes", Values::number),
            ("retentionDays", "AttachmentsRetentionDays", Values::number),
        ],
    );
}
