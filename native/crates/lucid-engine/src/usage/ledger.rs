// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Tokens and cost per model over all sessions (`usageLedger` in `tools/memory_data.ts`), with the totals per file
//! remembered in `lucid-usage-ledger.json`, which the TypeScript engine reads and writes too.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lucid_base::json;
use lucid_session::util::{js_string, truthy};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::sessions::{Index, Transcript, lines};
use super::{js, store};

/// Transcripts counted, newest first.
const MOST_FILES: usize = 1500;
/// The least time between two writes of the remembered totals.
const SAVE_EVERY: Duration = Duration::from_secs(60);

/// The sums of one model in one file, in the order of the file both engines share.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Sums {
    turns: f64,
    input: f64,
    output: f64,
    cache_read: f64,
    cache_write: f64,
    total: f64,
    c_input: f64,
    c_output: f64,
    c_read: f64,
    c_write: f64,
    c_total: f64,
}

const FIELDS: [&str; 11] = [
    "turns",
    "input",
    "output",
    "cacheRead",
    "cacheWrite",
    "total",
    "cInput",
    "cOutput",
    "cRead",
    "cWrite",
    "cTotal",
];

impl Sums {
    fn fields(&mut self) -> [&mut f64; 11] {
        [
            &mut self.turns,
            &mut self.input,
            &mut self.output,
            &mut self.cache_read,
            &mut self.cache_write,
            &mut self.total,
            &mut self.c_input,
            &mut self.c_output,
            &mut self.c_read,
            &mut self.c_write,
            &mut self.c_total,
        ]
    }

    fn add(&mut self, other: &Self) {
        let mut other = *other;
        for (to, from) in self.fields().into_iter().zip(other.fields()) {
            *to += *from;
        }
    }

    fn to_json(mut self) -> Value {
        let map: Map<String, Value> = FIELDS
            .iter()
            .zip(self.fields())
            .map(|(name, v)| ((*name).to_owned(), Value::from(*v)))
            .collect();
        Value::Object(map)
    }

    fn from_json(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        let mut sums = Self::default();
        for (name, to) in FIELDS.iter().zip(sums.fields()) {
            *to = number(map.get(*name));
        }
        Some(sums)
    }
}

/// `x ?? 0` of a count in a transcript. What is no number counts as nothing.
pub(super) fn number(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        _ => 0.0,
    }
}

/// The models of one file in the order it first names them.
type PerModel = Vec<(String, Sums)>;

/// What the ledger reads of a line of a transcript.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<Value>,
    model: Option<Value>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    usage: Option<Value>,
    model: Option<Value>,
}

fn models_of(path: &str) -> PerModel {
    let mut out = PerModel::new();
    let mut model = String::from("?");
    // A file that cannot be read counts as empty.
    let _ = lines(path.as_ref(), |line| {
        // Only these two kinds of line matter, and JSON.stringify writes both words as they are.
        if !(line.contains("\"usage\"") || line.contains("model_change")) {
            return true;
        }
        let Ok(line) = json::from_slice::<Line>(line.as_bytes()) else {
            return true;
        };
        let kind = line.kind.as_ref().and_then(Value::as_str);
        match (kind, line.model, line.message) {
            (Some("model_change"), Some(m), _) if truthy(&m) => model = js_string(&m),
            (Some("message"), _, Some(message)) => {
                let Some(usage) = message.usage.filter(truthy) else {
                    return true;
                };
                if let Some(m) = message.model.filter(truthy) {
                    model = js_string(&m);
                }
                add(&mut out, super::session::short_model_id(&model), &usage);
            }
            _ => {}
        }
        true
    });
    out
}

fn add(out: &mut PerModel, key: &str, usage: &Value) {
    let at = out.iter().position(|(m, _)| m == key).unwrap_or_else(|| {
        out.push((key.to_owned(), Sums::default()));
        out.len() - 1
    });
    let sums = &mut out[at].1;
    let of = |name: &str| number(usage.get(name));
    let cost = |name: &str| number(usage.get("cost").and_then(|c| c.get(name)));
    sums.turns += 1.0;
    sums.input += of("input");
    sums.output += of("output");
    sums.cache_read += of("cacheRead");
    sums.cache_write += of("cacheWrite");
    sums.total += match usage.get("totalTokens") {
        None | Some(Value::Null) => of("input") + of("output") + of("cacheRead") + of("cacheWrite"),
        total => number(total),
    };
    sums.c_input += cost("input");
    sums.c_output += cost("output");
    sums.c_read += cost("cacheRead");
    sums.c_write += cost("cacheWrite");
    sums.c_total += cost("total");
}

/// `ledgerProvider`.
fn provider(model: &str) -> &'static str {
    let m = model.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| m.contains(w));
    let o_series = m
        .strip_prefix('o')
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    if has(&["rag"]) {
        "asksage-rag"
    } else if has(&["ollama", "llama", "qwen", "mistral", "deepseek", "local"]) {
        "local"
    } else if has(&["claude", "anthropic"]) {
        "anthropic"
    } else if has(&["gpt", "openai"]) || o_series {
        "openai"
    } else if has(&["gemini", "google"]) {
        "google"
    } else {
        "other"
    }
}

/// How many of the transcripts were counted.
#[derive(Clone, Copy)]
enum Scanned {
    All(usize),
    /// The newest [`MOST_FILES`] of more.
    Newest(usize),
}

/// The ledger and what it remembers.
#[derive(Debug)]
pub(crate) struct Ledger {
    files: HashMap<String, (f64, Arc<PerModel>)>,
    /// Where the totals are remembered.
    store: PathBuf,
    loaded: bool,
    saved: Option<Instant>,
}

impl Ledger {
    pub(crate) fn new(store: PathBuf) -> Self {
        Self {
            files: HashMap::new(),
            store,
            loaded: false,
            saved: None,
        }
    }

    fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        // No store yet, or one that cannot be read: start empty.
        let Ok(bytes) = std::fs::read(&self.store) else {
            return;
        };
        let Ok(Value::Object(entries)) = json::from_slice::<Value>(&bytes) else {
            return;
        };
        for (path, entry) in entries {
            if let Some(entry) = remembered(&entry) {
                self.files.entry(path).or_insert(entry);
            }
        }
    }

    fn save(&self, scan: &[Transcript]) {
        let entries: Map<String, Value> = scan
            .iter()
            .filter_map(|file| {
                let (mtime, per) = self.files.get(&file.path)?;
                let per: Vec<Value> = per.iter().map(|(m, s)| json!([m, s.to_json()])).collect();
                Some((file.path.clone(), json!({ "mtime": mtime, "per": per })))
            })
            .collect();
        store::remember(&self.store, &js::stringify(&Value::Object(entries)));
    }

    /// The answer of `GET /api/usage`. Reads every transcript that changed since the last time.
    pub(crate) fn report(&mut self, sessions: &mut Index) -> Value {
        let generated = js::iso(js::now_ms());
        if !sessions.root().exists() {
            return report(&[], Scanned::All(0), &generated);
        }
        let all = sessions.list();
        let scan = &all[..all.len().min(MOST_FILES)];
        self.load();
        let mut read = false;
        let mut models: Vec<(String, f64, Sums)> = Vec::new();
        for file in scan {
            let known = self.files.get(&file.path);
            #[expect(clippy::float_cmp, reason = "the same file time gives the same number")]
            let fresh = known.is_some_and(|(mtime, _)| *mtime == file.mtime_ms);
            let per = if let (true, Some((_, per))) = (fresh, known) {
                Arc::clone(per)
            } else {
                let per = Arc::new(models_of(&file.path));
                self.files
                    .insert(file.path.clone(), (file.mtime_ms, Arc::clone(&per)));
                read = true;
                per
            };
            for (model, sums) in per.iter() {
                let at = models
                    .iter()
                    .position(|(m, ..)| m == model)
                    .unwrap_or_else(|| {
                        models.push((model.clone(), 0.0, Sums::default()));
                        models.len() - 1
                    });
                models[at].1 += 1.0;
                models[at].2.add(sums);
            }
        }
        if read && self.saved.is_none_or(|at| at.elapsed() > SAVE_EVERY) {
            self.saved = Some(Instant::now());
            self.save(scan);
        }
        let scanned = if all.len() > MOST_FILES {
            Scanned::Newest(scan.len())
        } else {
            Scanned::All(scan.len())
        };
        report(&models, scanned, &generated)
    }
}

/// One entry of the store; `None` when it is not whole, so that the file is read again.
fn remembered(entry: &Value) -> Option<(f64, Arc<PerModel>)> {
    let mtime = entry.get("mtime")?.as_f64()?;
    let mut per = PerModel::new();
    for pair in entry.get("per")?.as_array()? {
        let model = pair.get(0)?.as_str()?;
        let sums = Sums::from_json(pair.get(1)?)?;
        match per.iter_mut().find(|(m, _)| m == model) {
            Some(known) => known.1 = sums,
            None => per.push((model.to_owned(), sums)),
        }
    }
    Some((mtime, Arc::new(per)))
}

fn ratio(part: f64, whole: f64) -> f64 {
    if whole > 0.0 { part / whole } else { 0.0 }
}

fn report(models: &[(String, f64, Sums)], scanned: Scanned, generated: &str) -> Value {
    let (files, truncated) = match scanned {
        Scanned::All(files) => (files, false),
        Scanned::Newest(files) => (files, true),
    };
    let mut sorted: Vec<&(String, f64, Sums)> = models.iter().collect();
    sorted.sort_by(|a, b| {
        b.2.c_total
            .partial_cmp(&a.2.c_total)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let (mut sessions, mut turns, mut tokens, mut cost, mut savings) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let (mut read, mut denom) = (0.0, 0.0);
    // Subscription and local: cost and tokens.
    let mut by_source = [[0.0_f64; 2]; 2];
    let rows: Vec<Value> = sorted
        .into_iter()
        .map(|(model, seen, s)| {
            let provider = provider(model);
            let local = provider == "local";
            let prompt = s.cache_read + s.cache_write + s.input;
            let saved = s.c_read * 9.0;
            sessions += seen;
            turns += s.turns;
            tokens += s.total;
            cost += s.c_total;
            savings += saved;
            by_source[usize::from(local)][0] += s.c_total;
            by_source[usize::from(local)][1] += s.total;
            read += s.cache_read;
            denom += prompt;
            json!({
                "model": model,
                "provider": provider,
                "source": if local { "local" } else { "subscription" },
                "sessions": seen,
                "turns": s.turns,
                "tokens": { "input": s.input, "output": s.output, "cacheRead": s.cache_read, "cacheWrite": s.cache_write, "total": s.total },
                "cost": { "input": s.c_input, "output": s.c_output, "cacheRead": s.c_read, "cacheWrite": s.c_write, "total": s.c_total },
                "savings": saved,
                "cacheHitRate": ratio(s.cache_read, prompt),
            })
        })
        .collect();
    let [subscription, local] = by_source;
    json!({
        "models": rows,
        "totals": { "sessions": sessions, "turns": turns, "tokens": tokens, "cost": cost, "savings": savings, "cacheHitRate": ratio(read, denom) },
        "bySource": {
            "subscription": { "cost": subscription[0], "tokens": subscription[1] },
            "local": { "cost": local[0], "tokens": local[1] },
        },
        "files": js::count(files),
        "truncated": truncated,
        "generatedAt": generated,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::usage::testing::Folder;

    fn turn(model: &str, input: u32) -> String {
        format!(
            r#"{{"type":"message","message":{{"model":"{model}","usage":{{"input":{input},"output":1,"cost":{{"total":{input}}}}}}}}}"#
        )
    }

    fn session(dir: &Path, name: &str, lines: &[String]) {
        fs::create_dir_all(dir.join("s")).expect("made");
        fs::write(dir.join("s").join(name), lines.join("\n")).expect("written");
    }

    #[test]
    fn providers_are_told_from_the_model() {
        for (model, want) in [
            ("asksage-RAG", "asksage-rag"),
            ("Qwen4-35b", "local"),
            ("claude-opus-5-6", "anthropic"),
            ("gpt-6", "openai"),
            ("o3-mini", "openai"),
            ("opus", "other"),
            ("gemini-4", "google"),
        ] {
            assert_eq!(provider(model), want, "{model}");
        }
    }

    #[test]
    fn the_store_saves_reading_a_file_again_and_keeps_other_fields_of_the_original() {
        let dir = Folder::new();
        let root = dir.0.join("sessions");
        let store = dir.0.join("ledger.json");
        session(
            &root,
            "a.jsonl",
            &[turn("anthropic/claude-x", 3), turn("gpt-6", 5)],
        );
        let first = Ledger::new(store.clone()).report(&mut Index::new(root.clone()));
        assert_eq!(first["totals"]["cost"], json!(8.0));
        assert_eq!(first["models"][0]["model"], "gpt-6");
        assert_eq!(first["models"][1]["model"], "claude-x");
        let saved: Value = serde_json::from_slice(&fs::read(&store).expect("saved")).expect("JSON");
        let path = root
            .join("s")
            .join("a.jsonl")
            .to_string_lossy()
            .into_owned();
        assert_eq!(saved[&path]["per"][0][0], "claude-x");
        assert_eq!(saved[&path]["per"][0][1]["cTotal"], json!(3));

        // With the remembered mtime the content is not read again.
        let mut changed = saved;
        changed[&path]["per"][0][1]["cTotal"] = json!(100);
        fs::write(&store, changed.to_string()).expect("written");
        let second = Ledger::new(store).report(&mut Index::new(root));
        assert_eq!(second["totals"]["cost"], json!(105.0));
    }

    #[test]
    fn a_broken_store_entry_is_read_again() {
        let dir = Folder::new();
        let root = dir.0.join("sessions");
        let store = dir.0.join("ledger.json");
        session(&root, "a.jsonl", &[turn("claude-x", 3)]);
        let path = root.join("s").join("a.jsonl");
        let mtime = js::mtime_ms(&fs::metadata(&path).expect("there"));
        let broken = json!({ path.to_string_lossy(): { "mtime": mtime, "per": [["claude-x"]] } });
        fs::write(&store, broken.to_string()).expect("written");
        let got = Ledger::new(store).report(&mut Index::new(root));
        assert_eq!(got["totals"]["cost"], json!(3.0));
    }

    #[test]
    fn no_sessions_folder_is_an_empty_ledger_and_writes_nothing() {
        let dir = Folder::new();
        let store = dir.0.join("ledger.json");
        let got = Ledger::new(store.clone()).report(&mut Index::new(dir.0.join("none")));
        assert_eq!(got["files"], json!(0));
        assert_eq!(got["models"], json!([]));
        assert!(!store.exists());
    }

    #[test]
    fn the_newest_1500_transcripts_count() {
        let dir = Folder::new();
        let root = dir.0.join("sessions");
        for i in 0..=MOST_FILES {
            session(&root, &format!("{i}.jsonl"), &[turn("claude-x", 1)]);
        }
        let got = Ledger::new(dir.0.join("ledger.json")).report(&mut Index::new(root));
        assert_eq!(got["files"], json!(MOST_FILES));
        assert_eq!(got["truncated"], json!(true));
        assert_eq!(got["totals"]["turns"], json!(1500.0));
    }
}
