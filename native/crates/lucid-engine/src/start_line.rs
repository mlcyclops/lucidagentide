// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The start line (`docs/parity/engine-start-line.md`): what a program is told at its start and nobody else is, as one
//! line on its standard input. This program reads one from the app and writes one to the TypeScript engine.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::io::{self, BufRead};
use std::path::Path;
use std::sync::PoisonError;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::engine::HandOver;
use crate::owners::{Group, Owner, OwnerTable};
use crate::proof::Secret;
use crate::voice;

/// Announces the line: `stdin`.
pub const ANNOUNCED: &str = "LUCID_ENGINE_HANDOFF";
/// The longest line.
const LONGEST: u64 = 1024 * 1024;

/// What the app tells. The other fields of the line are this program's own to set.
#[derive(Clone, Default)]
pub struct Told {
    /// The UI token of this start.
    pub main_token: String,
    /// The key of the main-only vault routes.
    pub vault_token: Option<String>,
    /// The token for settings changes between programs (`docs/parity/settings-path.md`).
    pub settings_token: Option<String>,
    /// Stored credentials for the engine, by the variable name it uses for each.
    pub credentials: BTreeMap<String, String>,
    /// omp stops after this time without use, in milliseconds. `None`: the time of the session.
    pub omp_idle_ms: Option<u32>,
}

/// What this program's chat left to the TypeScript engine, which has it from now on.
#[derive(Debug, Clone, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the line")]
pub struct LeftChat {
    /// What the composer was set to.
    pub mode: &'static str,
    /// Whether there was a conversation.
    pub session: bool,
}

/// Nothing of it is ever printed.
impl fmt::Debug for Told {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Told").finish_non_exhaustive()
    }
}

/// Why the line was not taken. It never holds any part of the line.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Refused {
    /// Announced in another way.
    #[error("{ANNOUNCED} names a way this program does not know (it knows \"stdin\")")]
    Announcement,
    /// Standard input ended first.
    #[error("the program that started it announced a line on standard input and none came")]
    NoLine,
    /// Longer than 1 MiB.
    #[error("the line on standard input is too long")]
    TooLong,
    /// Not an object.
    #[error("the line on standard input is not a JSON object")]
    NoObject,
    /// Another version.
    #[error("the line on standard input has a version this program does not know (it knows 1)")]
    Version,
    /// This field does not fit.
    #[error("{0} is missing from the line on standard input or does not fit")]
    Field(&'static str),
}

/// Whether a line was announced to this program.
///
/// # Errors
/// It was, in a way this program does not know.
pub fn announced(value: Option<&OsStr>) -> Result<bool, Refused> {
    match value {
        Some(way) if way == "stdin" => Ok(true),
        Some(way) if !way.is_empty() => Err(Refused::Announcement),
        _ => Ok(false),
    }
}

/// Reads the line. Blocks until it is there or the input ends, and reads nothing as anything after it.
///
/// # Errors
/// There is none, or it is not one this program takes.
pub fn read(input: impl BufRead) -> Result<Told, Refused> {
    let mut line = Vec::new();
    // An error counts as the end of the input.
    let _ = input.take(LONGEST + 1).read_until(b'\n', &mut line);
    if line.pop_if(|b| *b == b'\n').is_some() {
        parse(&line)
    } else if u64::try_from(line.len()).is_ok_and(|n| n > LONGEST) {
        Err(Refused::TooLong)
    } else {
        Err(Refused::NoLine)
    }
}

fn parse(line: &[u8]) -> Result<Told, Refused> {
    // Its own error would quote the text.
    let Ok(Value::Object(line)) = serde_json::from_slice(line) else {
        return Err(Refused::NoObject);
    };
    if line.get("v").and_then(Value::as_f64) != Some(1.0) {
        return Err(Refused::Version);
    }
    let main = token(&line, "mainToken")?;
    Ok(Told {
        main_token: main.ok_or(Refused::Field("mainToken"))?,
        vault_token: token(&line, "vaultToken")?,
        settings_token: token(&line, "settingsToken")?,
        credentials: match line.get("credentials") {
            None => BTreeMap::new(),
            Some(Value::Object(all)) => credentials(all),
            Some(_) => return Err(Refused::Field("credentials")),
        },
        omp_idle_ms: time(&line, "ompIdleMs")?,
    })
}

/// `isToken` (`desktop/engine_handoff.ts`).
fn token(line: &Map<String, Value>, field: &'static str) -> Result<Option<String>, Refused> {
    let Some(given) = line.get(field) else {
        return Ok(None);
    };
    given
        .as_str()
        .filter(|t| (32..=512).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_graphic()))
        .map(|t| Some(t.to_owned()))
        .ok_or(Refused::Field(field))
}

/// `isTime` (`desktop/engine_handoff.ts`).
fn time(line: &Map<String, Value>, field: &'static str) -> Result<Option<u32>, Refused> {
    let Some(given) = line.get(field) else {
        return Ok(None);
    };
    let fits = |ms: &u32| (1..=0x7fff_ffff).contains(ms);
    let ms = given.as_u64().and_then(|ms| u32::try_from(ms).ok());
    ms.filter(fits).map(Some).ok_or(Refused::Field(field))
}

/// An entry that does not fit is left out: one stored entry must not keep the engine from starting.
fn credentials(all: &Map<String, Value>) -> BTreeMap<String, String> {
    let fits = |name: &str| {
        name.strip_prefix("LUCID_").is_some_and(|rest| {
            let ok = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
            !rest.is_empty() && rest.bytes().all(ok)
        })
    };
    all.iter()
        .filter_map(|(name, value)| Some((name, value.as_str()?)))
        .filter(|(name, value)| fits(name) && !value.is_empty() && !value.contains('\0'))
        .map(|(name, value)| (name.clone(), value.to_owned()))
        .collect()
}

/// omp and whisper-server start when they are needed and stop after this time without use, 10 minutes, when the app
/// names no other for omp (`docs/parity/lean-start.md`).
pub(crate) const IDLE_STOP_MS: u32 = 10 * 60 * 1000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Line<'a> {
    v: u8,
    main_token: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    vault_token: Option<&'a str>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    credentials: &'a BTreeMap<String, String>,
    public_port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    settings_token: Option<&'a str>,
    engine_socket: &'a Path,
    engine_secret: &'a str,
    omp_idle_ms: u32,
    /// Absent while this program owns `voice`: with it the engine would start a server for a clip it is lent.
    #[serde(skip_serializing_if = "Option::is_none")]
    whisper_idle_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    internal_token: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat: Option<LeftChat>,
    /// The key and the address of the door of the group `personal`, both only while this program owns it.
    #[serde(skip_serializing_if = "Option::is_none")]
    personal_key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    personal_url: Option<String>,
    owners: BTreeMap<&'a str, Owner>,
}

/// The line for an engine that listens on `socket`, proves itself with `secret` and has its part of `owners`, its newline
/// included.
pub(crate) fn write(
    what: &HandOver,
    socket: &Path,
    secret: &Secret,
    owners: &OwnerTable,
) -> io::Result<Vec<u8>> {
    let personal = what
        .personal_key
        .as_deref()
        .filter(|_| owners.is_ours("personal"));
    let mut line = serde_json::to_vec(&Line {
        v: 1,
        main_token: &what.told.main_token,
        vault_token: what.told.vault_token.as_deref(),
        credentials: &what.told.credentials,
        public_port: what.public_port,
        settings_token: what.told.settings_token.as_deref(),
        engine_socket: socket,
        engine_secret: secret.expose(),
        omp_idle_ms: what.told.omp_idle_ms.unwrap_or(IDLE_STOP_MS),
        whisper_idle_ms: (!voice::owned(owners)).then_some(IDLE_STOP_MS),
        internal_token: what.internal_token.as_deref(),
        chat: (what.chat.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .clone(),
        personal_key: personal,
        personal_url: personal
            .map(|_| format!("http://127.0.0.1:{}/internal/personal", what.public_port)),
        owners: owners
            .groups()
            .map(|g| (g.name(), Group::owner(g)))
            .collect(),
    })?;
    line.push(b'\n');
    Ok(line)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    const TABLE: &str = r#"{ "version": 1, "groups": [
        { "name": "skills", "step": 1, "owner": "rust", "routes": [], "files": [] },
        { "name": "usage", "step": 1, "owner": "typescript", "routes": [], "files": [] }] }"#;

    /// The published cases, read as the app's line, and what an engine takes written again.
    #[test]
    fn the_line_is_read_and_written_as_the_cases_have_it() {
        let cases = include_str!("../../../../desktop/engine_handoff_cases.json");
        let cases: Value = serde_json::from_str(cases).expect("JSON");
        let (mut taken, mut refused, mut written) = (0, 0, 0);
        for case in cases["cases"].as_array().expect("cases") {
            let name = &case["name"];
            let text = case["line"].as_str().expect("a line");
            let got = read(format!("{text}\nmore").as_bytes());
            let accept = &case["accept"];
            if accept.is_null() {
                let why = case["refuse"].as_str().expect("a reason");
                // Fields that this program sets and does not read.
                let own = [
                    "publicPort",
                    "engineSocket",
                    "engineSecret",
                    "whisperIdleMs",
                    "internalToken",
                    "personalKey",
                    "personalUrl",
                    "owners",
                    "chat",
                ];
                if own.contains(&why) {
                    continue;
                }
                let got = got.expect_err("refused");
                let same = match got {
                    Refused::NoObject => why == "json",
                    Refused::Version => why == "version",
                    Refused::Field(field) => why == field,
                    _ => false,
                };
                assert!(same, "{name}: {got}");
                refused += 1;
                continue;
            }
            let got = got.unwrap_or_else(|e| panic!("{name}: {e}"));
            let field = |name: &str| accept[name].as_str();
            assert_eq!(Some(got.main_token.as_str()), field("mainToken"), "{name}");
            assert_eq!(got.vault_token.as_deref(), field("vaultToken"), "{name}");
            assert_eq!(
                got.settings_token.as_deref(),
                field("settingsToken"),
                "{name}"
            );
            assert_eq!(
                serde_json::to_value(&got.credentials).expect("JSON"),
                accept["credentials"],
                "{name}"
            );
            taken += 1;
            // This side always names the owners.
            let (Some(secret), true) = (field("engineSecret"), accept["owners"].is_object()) else {
                continue;
            };
            let port = accept["publicPort"].as_u64().expect("a port");
            let socket = Path::new(field("engineSocket").expect("a path"));
            let what = HandOver {
                public_port: port.try_into().expect("a port"),
                nonce: String::new(),
                internal_token: field("internalToken").map(str::to_owned),
                personal_key: None,
                told: got,
                chat: Arc::default(),
            };
            let table = OwnerTable::from_json(TABLE).expect("a table");
            let line = write(&what, socket, &Secret::given(secret), &table);
            let line = line.expect("a line");
            let line = line.strip_suffix(b"\n").expect("a newline");
            let line: Value = serde_json::from_slice(line).expect("JSON");
            assert_eq!(line, serde_json::from_str::<Value>(text).expect("JSON"));
            written += 1;
        }
        assert!(taken > 5 && refused > 10 && written > 0);
    }

    #[test]
    fn the_engine_gets_no_time_for_whisper_while_this_program_owns_voice() {
        let what = HandOver {
            public_port: 1,
            nonce: String::new(),
            internal_token: None,
            personal_key: None,
            told: Told::default(),
            chat: Arc::default(),
        };
        for (owner, has) in [("typescript", true), ("rust", false)] {
            let table = OwnerTable::embedded()
                .with_owners(&format!(r#"{{ "voice": "{owner}" }}"#))
                .expect("a table");
            let line = write(&what, Path::new("s"), &Secret::given("x"), &table).expect("a line");
            let line: Value = serde_json::from_slice(&line).expect("JSON");
            assert_eq!(line.get("whisperIdleMs").is_some(), has, "{owner}");
            assert_eq!(line["ompIdleMs"], IDLE_STOP_MS, "{owner}");
        }
    }

    #[test]
    fn what_the_chat_left_is_told_as_the_cases_have_it() {
        let cases = include_str!("../../../../desktop/engine_handoff_cases.json");
        let left = LeftChat {
            mode: "ask",
            session: true,
        };
        let what = HandOver {
            public_port: 1,
            nonce: String::new(),
            internal_token: None,
            told: Told::default(),
            chat: Arc::new(Mutex::new(Some(left))),
            personal_key: None,
        };
        let table = OwnerTable::embedded();
        let line = write(&what, Path::new("s"), &Secret::given("x"), &table).expect("a line");
        let line: Value = serde_json::from_slice(&line).expect("JSON");
        let cases: Value = serde_json::from_str(cases).expect("JSON");
        let all = cases["cases"].as_array().expect("cases");
        let told = all.iter().find(|c| c["accept"]["chat"].is_object());
        assert_eq!(line["chat"], told.expect("a case")["accept"]["chat"]);
    }

    #[test]
    fn a_line_has_an_end_and_a_longest_length() {
        let longest = usize::try_from(LONGEST).expect("small");
        for (input, why) in [
            (String::new(), "none came"),
            (r#"{"v":1}"#.to_owned(), "none came"),
            ("x".repeat(longest + 1), "too long"),
            (format!("{}\n", "x".repeat(longest)), "not a JSON object"),
        ] {
            let got = read(input.as_bytes()).expect_err("refused").to_string();
            assert!(got.contains(why), "{got}");
        }
    }

    #[test]
    fn only_standard_input_is_known() {
        assert!(!announced(None).expect("nothing"));
        assert!(!announced(Some("".as_ref())).expect("nothing"));
        assert!(announced(Some("stdin".as_ref())).expect("known"));
        announced(Some("fd3".as_ref())).expect_err("unknown");
    }

    #[test]
    fn what_is_told_is_not_printed() {
        let told = Told {
            main_token: "SECRET".to_owned(),
            ..Told::default()
        };
        assert_eq!(format!("{told:?}"), "Told { .. }");
        let what = HandOver {
            public_port: 1,
            nonce: String::new(),
            told,
            internal_token: Some("SECRET".to_owned()),
            chat: Arc::default(),
            personal_key: None,
        };
        assert_eq!(format!("{what:?}"), "HandOver { .. }");
    }
}
