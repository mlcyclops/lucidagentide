// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One session's turns (`tools/session_metrics.ts`): what the memory view shows of the chat that is open.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;

use lucid_base::json;
use lucid_session::util::{js_string, truthy};
use serde_json::{Value, json};

use super::js;
use super::ledger::number;
use super::sessions::{Transcript, head, lines};

/// Parsed transcripts that are kept.
const PARSED: usize = 24;
/// What is read of a transcript to find its first line.
const FIRST_LINE: u64 = 4096;

/// `CTX_WINDOW`: context windows by short model id.
const WINDOWS: &[(&str, u32)] = &[
    ("claude-fable-5-2", 1_000_000),
    ("claude-mythos-5-2", 1_000_000),
    ("claude-fable-5-1", 1_000_000),
    ("claude-mythos-5-1", 1_000_000),
    ("gpt-6-astra", 1_000_000),
    ("claude-fable-5", 1_000_000),
    ("claude-opus-5-5", 1_000_000),
    ("claude-opus-5", 1_000_000),
    ("claude-opus-4-8", 1_000_000),
    ("claude-opus-4-7", 1_000_000),
    ("claude-opus-4-6", 1_000_000),
    ("claude-sonnet-4-6", 1_000_000),
    ("claude-sonnet-4-5", 1_000_000),
    ("claude-haiku-4-5", 200_000),
    ("claude-sonnet-5-5", 1_000_000),
    ("claude-haiku-5-5", 1_000_000),
    ("gpt-5.2", 256_000),
    ("gpt-5.5", 256_000),
    ("gpt-5.4", 256_000),
    ("gpt-5.1", 256_000),
    ("gpt-5", 256_000),
    ("gpt-5-mini", 256_000),
    ("gpt-4.1", 1_000_000),
    ("gpt-o3", 200_000),
    ("gpt-o3-mini", 200_000),
    ("gpt-o4-mini", 200_000),
    ("google-claude-45-opus", 200_000),
    ("google-claude-45-sonnet", 200_000),
    ("aws-bedrock-claude-45-sonnet-gov", 200_000),
    ("claude-opus-4", 200_000),
    ("claude-sonnet-4", 200_000),
    ("google-gemini-3.1-pro-com", 1_000_000),
    ("google-gemini-3.5-flash-gov", 1_000_000),
    ("google-gemini-2.5-pro", 1_000_000),
    ("google-gemini-2.5-flash", 1_000_000),
    ("gemini-4-argon", 1_000_000),
    ("gemini-3.8-flash", 1_000_000),
    ("gemini-4-neon", 1_048_576),
    ("gemini-4-hydrogen", 1_048_576),
    ("gemini-4-carbon", 1_048_576),
    ("amazon/ergo-1.0", 1_048_576),
    ("openai-codex/gpt-6.3-astra", 922_000),
    ("openai/gpt-6.3-astra", 272_000),
    ("rag", 256_000),
];

/// `shortModelId`: without `anthropic/` and then without `asksage-<word>/`.
pub(super) fn short_model_id(model: &str) -> &str {
    let model = model.strip_prefix("anthropic/").unwrap_or(model);
    model
        .strip_prefix("asksage-")
        .and_then(|rest| rest.split_once('/'))
        .filter(|(word, _)| !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase()))
        .map_or(model, |(_, id)| id)
}

/// `sessionCtxWindow`: the window of the model on the route the session ran on.
fn window(model: &str, provider: Option<&str>) -> u32 {
    let routed;
    let model = match provider {
        Some(p) if !p.is_empty() && !model.contains('/') => {
            routed = format!("{p}/{model}");
            &routed
        }
        _ => model,
    };
    let row = |id: &str| WINDOWS.iter().find(|(m, _)| *m == id).map(|(_, w)| *w);
    row(short_model_id(model))
        .or_else(|| row(model))
        .or_else(|| row(model.split_once('/').map_or(model, |(_, id)| id)))
        .unwrap_or(200_000)
}

#[derive(Debug, Clone, Copy)]
struct Turn {
    prompt: f64,
    cache_read: f64,
    cache_write: f64,
    input: f64,
    cost: f64,
}

#[derive(Debug)]
struct Session {
    started: Value,
    model: String,
    provider: Option<String>,
    turns: Vec<Turn>,
}

fn parse(path: &Path) -> std::io::Result<Session> {
    let mut s = Session {
        started: Value::from("?"),
        model: "?".to_owned(),
        provider: None,
        turns: Vec::new(),
    };
    lines(path, |line| {
        if !(line.contains("\"usage\"")
            || line.contains("model_change")
            || line.contains("\"session\""))
        {
            return true;
        }
        let Ok(mut o) = json::parse(line) else {
            return true;
        };
        match o.get("type").and_then(Value::as_str) {
            Some("session") => {
                if let Some(at) = o.get_mut("timestamp").filter(|t| !t.is_null()) {
                    s.started = at.take();
                }
            }
            Some("model_change") => {
                if let Some(m) = o.get("model").filter(|m| truthy(m)) {
                    s.model = js_string(m);
                    s.provider = None;
                }
            }
            Some("message") => {
                let Some(message) = o.get("message") else {
                    return true;
                };
                let Some(usage) = message.get("usage").filter(|u| truthy(u)) else {
                    return true;
                };
                if let Some(m) = message.get("model").filter(|m| truthy(m)) {
                    s.model = js_string(m);
                    s.provider = message
                        .get("provider")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                }
                let (input, cache_read, cache_write) = (
                    number(usage.get("input")),
                    number(usage.get("cacheRead")),
                    number(usage.get("cacheWrite")),
                );
                s.turns.push(Turn {
                    prompt: input + cache_read + cache_write,
                    cache_read,
                    cache_write,
                    input,
                    cost: number(usage.get("cost").and_then(|c| c.get("total"))),
                });
            }
            _ => {}
        }
        true
    })?;
    Ok(s)
}

/// The parsed transcripts, by path and file time.
#[derive(Debug, Default)]
pub(crate) struct Sessions(VecDeque<(String, f64, Arc<Session>)>);

impl Sessions {
    /// The `session` part of the memory snapshot for the transcript at `path`; `home` is shown as `~`.
    ///
    /// # Errors
    /// The transcript cannot be read.
    pub(crate) fn snapshot(&mut self, path: &str, home: &str) -> std::io::Result<Value> {
        let mtime = std::fs::metadata(path).map_or(0.0, |m| js::mtime_ms(&m));
        let known = self.0.iter().position(|(p, ..)| p == path);
        #[expect(clippy::float_cmp, reason = "the same file time gives the same number")]
        let fresh = known.filter(|&i| mtime != 0.0 && self.0[i].1 == mtime);
        let session = if let Some(i) = fresh {
            Arc::clone(&self.0[i].2)
        } else {
            let session = Arc::new(parse(path.as_ref())?);
            if mtime != 0.0 {
                if let Some(i) = known {
                    self.0.remove(i);
                }
                self.0
                    .push_back((path.to_owned(), mtime, Arc::clone(&session)));
                if self.0.len() > PARSED {
                    self.0.pop_front();
                }
            }
            session
        };
        Ok(snapshot(path, home, &session))
    }
}

fn snapshot(path: &str, home: &str, s: &Session) -> Value {
    let sum = |of: fn(&Turn) -> f64| s.turns.iter().fold(0.0, |a, t| a + of(t));
    let read = sum(|t| t.cache_read);
    let write = sum(|t| t.cache_write);
    let fresh = sum(|t| t.input);
    let cost = sum(|t| t.cost);
    let prompts: Vec<f64> = s.turns.iter().map(|t| t.prompt).collect();
    let all = read + write + fresh;
    json!({
        "path": path.replacen(home, "~", 1),
        "model": s.model,
        "turns": js::count(s.turns.len()),
        "window": window(&s.model, s.provider.as_deref()),
        "current": prompts.last().copied().unwrap_or(0.0),
        "peak": prompts.iter().copied().reduce(f64::max).unwrap_or(0.0),
        "prompts": prompts,
        "cache": { "read": read, "write": write, "fresh": fresh, "hit": if all > 0.0 { read / all } else { 0.0 } },
        "cost": cost,
        "started": s.started,
    })
}

/// `sessionPathById`: the newest transcript whose name holds the id.
pub(crate) fn path_by_id<'a>(files: &'a [Transcript], id: &str) -> Option<&'a str> {
    files
        .iter()
        .find(|f| f.name.contains(id))
        .map(|f| f.path.as_str())
}

/// `newestSessionFor`: the newest transcript whose first line says it ran in `cwd`, else the newest one.
pub(crate) fn newest_for<'a>(files: &'a [Transcript], cwd: Option<&str>) -> Option<&'a str> {
    let ran_here = |f: &&Transcript| {
        let Some(text) = head(f.path.as_ref(), FIRST_LINE) else {
            return false;
        };
        let first = text.split('\n').next().unwrap_or_default();
        json::parse(first).is_ok_and(|o| {
            o.get("type").and_then(Value::as_str) == Some("session")
                && cwd.is_some()
                && o.get("cwd").and_then(Value::as_str) == cwd
        })
    };
    files
        .iter()
        .find(ran_here)
        .or_else(|| files.first())
        .map(|f| f.path.as_str())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::usage::testing::Folder;

    #[test]
    fn short_ids_and_windows() {
        assert_eq!(short_model_id("anthropic/claude-x"), "claude-x");
        assert_eq!(short_model_id("asksage-gov/aws-x"), "aws-x");
        assert_eq!(short_model_id("anthropic/asksage-a/x"), "x");
        assert_eq!(short_model_id("asksage-/x"), "asksage-/x");
        assert_eq!(window("claude-haiku-4-5", None), 200_000);
        assert_eq!(window("gemini-4-neon", None), 1_048_576);
        assert_eq!(window("google/gemini-4-argon", None), 1_000_000);
        assert_eq!(window("gpt-6.3-astra", Some("openai-codex")), 922_000);
        assert_eq!(window("gpt-6.3-astra", Some("openai")), 272_000);
        assert_eq!(window("unknown", Some("x")), 200_000);
    }

    #[test]
    fn a_transcript_is_summed_and_shown_under_the_home_sign() {
        let dir = Folder::new();
        let path = dir.0.join("a.jsonl");
        fs::write(
            &path,
            concat!(
                r#"{"type":"session","cwd":"/w","timestamp":"2026-01-02T03:04:05.000Z"}"#, "\n",
                r#"{"type":"model_change","model":"anthropic/claude-haiku-4-5"}"#, "\n",
                r#"{"type":"message","message":{"usage":{"input":10,"cacheRead":30,"cacheWrite":5,"cost":{"total":0.5}}}}"#, "\n",
                "not json\n",
                r#"{"type":"message","message":{"usage":{"input":1,"cacheRead":2}}}"#, "\n",
            ),
        )
        .expect("written");
        let text = path.to_string_lossy().into_owned();
        let home = dir.0.to_string_lossy().into_owned();
        let got = Sessions::default().snapshot(&text, &home).expect("read");
        assert_eq!(got["path"], json!(text.replacen(&home, "~", 1)));
        assert_eq!(got["prompts"], json!([45.0, 3.0]));
        assert_eq!(got["current"], json!(3.0));
        assert_eq!(got["peak"], json!(45.0));
        assert_eq!(got["window"], json!(200_000));
        assert_eq!(got["cache"]["hit"], json!(32.0 / 48.0));
        assert_eq!(got["started"], "2026-01-02T03:04:05.000Z");
    }

    #[test]
    fn the_session_of_this_folder_else_the_newest() {
        let dir = Folder::new();
        let file = |name: &str, cwd: &str| {
            let path = dir.0.join(name);
            fs::write(
                &path,
                format!("{{\"type\":\"session\",\"cwd\":\"{cwd}\"}}\n"),
            )
            .expect("written");
            Transcript {
                path: path.to_string_lossy().into_owned(),
                name: name.to_owned(),
                mtime_ms: 0.0,
            }
        };
        let files = [
            file("new_id1.jsonl", "/other"),
            file("old_id2.jsonl", "/here"),
        ];
        assert_eq!(
            newest_for(&files, Some("/here")),
            Some(files[1].path.as_str())
        );
        assert_eq!(
            newest_for(&files, Some("/none")),
            Some(files[0].path.as_str())
        );
        assert_eq!(path_by_id(&files, "id2"), Some(files[1].path.as_str()));
        assert_eq!(path_by_id(&files, "id3"), None);
    }
}
