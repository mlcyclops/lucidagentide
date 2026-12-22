// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/ailoc_read.ts: the read side of the AI-LOC ledger.
use crate::util::{cmp_utf16, home_dir, js_number, js_string, js_trim, truthy};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// None when no home directory is known.
pub fn ailoc_log_path() -> Option<PathBuf> {
    Some(home_dir()?.join(".omp").join("lucid-ailoc.jsonl"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiLocSample {
    pub id: String,
    pub ts: f64,
    pub model: String,
    pub identity: String,
    pub identity_source: String,
    pub repo: String,
    pub file_path: Option<String>,
    pub tool: String,
    pub added: f64,
    pub removed: f64,
    pub session_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiLocTotals {
    pub added: f64,
    pub removed: f64,
    pub edits: usize,
    pub models: usize,
    pub repos: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiLocByModel {
    pub model: String,
    pub added: f64,
    pub removed: f64,
    pub edits: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiLocRow {
    pub model: String,
    pub repo: String,
    pub identity: String,
    pub identity_source: String,
    pub edits: usize,
    pub added: f64,
    pub removed: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiLocSummary {
    pub totals: AiLocTotals,
    pub by_model: Vec<AiLocByModel>,
    pub rows: Vec<AiLocRow>,
    pub identities: Vec<String>,
    pub generated_at: String,
}

/// `String(o[k] ?? d)`.
fn str_or(o: &Value, k: &str, d: &str) -> String {
    match o.get(k) {
        None | Some(Value::Null) => d.to_string(),
        Some(v) => js_string(v),
    }
}

fn num_or0(o: &Value, k: &str) -> f64 {
    o.get(k).map_or(0.0, js_number)
}

pub fn read_ailoc_samples(log_path: Option<&Path>) -> Vec<AiLocSample> {
    let default;
    let path = match log_path {
        Some(p) => p,
        None => {
            let Some(d) = ailoc_log_path() else {
                return Vec::new();
            };
            default = d;
            &default
        }
    };
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut out = Vec::new();
    for line in text.split('\n') {
        if js_trim(line).is_empty() {
            continue;
        }
        let Ok(o) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(model) = o.get("model").and_then(Value::as_str) else {
            continue;
        };
        out.push(AiLocSample {
            id: str_or(&o, "id", ""),
            ts: num_or0(&o, "ts"),
            model: model.to_string(),
            identity: str_or(&o, "identity", "unknown"),
            identity_source: str_or(&o, "identitySource", "unknown"),
            repo: str_or(&o, "repo", ""),
            file_path: match o.get("filePath") {
                None | Some(Value::Null) => None,
                Some(v) => Some(js_string(v)),
            },
            tool: str_or(&o, "tool", "edit"),
            added: num_or0(&o, "added"),
            removed: num_or0(&o, "removed"),
            session_id: o.get("sessionId").filter(|v| truthy(v)).map(js_string),
        });
    }
    out
}

pub fn aggregate_ailoc(samples: &[AiLocSample], now: &str) -> Option<AiLocSummary> {
    if samples.is_empty() {
        return None;
    }
    let mut by_model: Vec<AiLocByModel> = Vec::new();
    let mut model_ix: HashMap<&str, usize> = HashMap::new();
    let mut rows: Vec<AiLocRow> = Vec::new();
    let mut row_ix: HashMap<(&str, &str, &str), usize> = HashMap::new();
    let mut models: HashSet<&str> = HashSet::new();
    let mut repos: HashSet<&str> = HashSet::new();
    let mut identities: HashSet<&str> = HashSet::new();
    let (mut t_added, mut t_removed) = (0.0, 0.0);
    for s in samples {
        t_added += s.added;
        t_removed += s.removed;
        models.insert(&s.model);
        if !s.repo.is_empty() {
            repos.insert(&s.repo);
        }
        identities.insert(&s.identity);
        let mi = *model_ix.entry(&s.model).or_insert_with(|| {
            by_model.push(AiLocByModel {
                model: s.model.clone(),
                added: 0.0,
                removed: 0.0,
                edits: 0,
            });
            by_model.len() - 1
        });
        let m = &mut by_model[mi];
        m.added += s.added;
        m.removed += s.removed;
        m.edits += 1;
        let gi = *row_ix
            .entry((&s.model, &s.repo, &s.identity))
            .or_insert_with(|| {
                rows.push(AiLocRow {
                    model: s.model.clone(),
                    repo: s.repo.clone(),
                    identity: s.identity.clone(),
                    identity_source: s.identity_source.clone(),
                    edits: 0,
                    added: 0.0,
                    removed: 0.0,
                });
                rows.len() - 1
            });
        let g = &mut rows[gi];
        g.added += s.added;
        g.removed += s.removed;
        g.edits += 1;
    }
    // JS sort comparator `b.added - a.added`: stable; NaN differences compare as equal.
    by_model.sort_by(|a, b| {
        (b.added - a.added)
            .partial_cmp(&0.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    rows.sort_by(|a, b| {
        (b.added - a.added)
            .partial_cmp(&0.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    rows.truncate(50);
    let mut ids: Vec<String> = identities.into_iter().map(String::from).collect();
    ids.sort_by(|a, b| cmp_utf16(a, b));
    Some(AiLocSummary {
        totals: AiLocTotals {
            added: t_added,
            removed: t_removed,
            edits: samples.len(),
            models: models.len(),
            repos: repos.len(),
        },
        by_model,
        rows,
        identities: ids,
        generated_at: now.to_string(),
    })
}
