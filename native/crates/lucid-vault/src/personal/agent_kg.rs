// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What an agent may read from and write to the personal graph (`harness/personal/agent_kg.ts` with `agentRecall`
//! and `agentRetain` of `desktop/personal.ts`).
//!
//! Fail-closed both ways. A locked store gives no hits and refuses a write with a reason, so "could not look" never
//! reads as "nothing there". A blocked or unknown trust label neither writes nor comes back. The ranking runs over
//! the decrypted graph in memory: there is no index file.

use std::collections::HashMap;

use lucid_policy::promotion_gate::{TrustLabel, most_severe};

use super::ops::{self, NewFact, Scope, UserKind, lower, squash, trim};
use super::{Fact, Graph, Object, Text, Value};
use crate::vault_hint::VaultScope;

/// Hits when the caller asks for no count.
pub const DEFAULT_LIMIT: usize = 8;
/// The most hits there are.
pub const MAX_LIMIT: usize = 25;
/// The longest subject, in UTF-16 units.
pub const MAX_SUBJECT_CHARS: usize = 160;
/// The longest statement, in UTF-16 units.
pub const MAX_TEXT_CHARS: usize = 600;

/// The refusal of a write while the store is locked. A model reads it.
pub const LOCKED_WRITE_REASON: &str = "The personal knowledge graph is locked, so nothing was stored. The user can \
     unlock it in the Knowledge panel; ask them to unlock it if this fact is worth keeping. Do not retry until then.";
/// The reason of a read that could not look. A model reads it.
pub const LOCKED_READ_REASON: &str = "The personal knowledge graph is locked, so it could not be searched. This does \
     not mean the user has no stored facts. They can unlock it in the Knowledge panel. Do not retry until then.";

/// Whether a fact of this label may be written or recalled at all.
pub fn trust_admits(label: &Text) -> bool {
    label
        .as_str()
        .and_then(TrustLabel::parse)
        .is_some_and(|l| !l.blocked())
}

fn fold(text: &Text) -> Text {
    squash(&lower(text))
}

/// The kind an agent's word names, bare (`preference`) or whole (`user:preference`).
pub fn normalize_kind(raw: Option<&Value>) -> Option<UserKind> {
    let Some(Value::String(raw)) = raw else {
        return None;
    };
    let folded = fold(raw);
    let folded = folded.as_str()?;
    UserKind::ALL.into_iter().find(|kind| {
        let name = kind.as_str();
        !folded.is_empty() && (name == folded || name.strip_prefix("user:") == Some(folded))
    })
}

/// One fact a search found (`KgHit`).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Hit {
    /// The fact.
    pub id: Text,
    /// The kind of its node.
    pub kind: Text,
    /// The name of its node.
    pub subject: Text,
    /// The sentence.
    pub text: Text,
    /// `trusted` or `untrusted`.
    pub trust: Text,
    /// As stored.
    pub confidence: Option<Value>,
    /// 3 for the whole query, 2 for every word of it, below 1.5 for some.
    pub score: f64,
}

impl Hit {
    fn ranked_confidence(&self) -> f64 {
        match self.confidence {
            Some(Value::Number(n)) => n,
            _ => 0.0,
        }
    }

    /// The JSON of `KgHit`.
    pub fn to_object(&self) -> Object {
        let mut out = Object::new()
            .with("id", self.id.clone())
            .with("kind", self.kind.clone())
            .with("subject", self.subject.clone())
            .with("text", self.text.clone())
            .with("trust", self.trust.clone());
        if let Some(confidence) = &self.confidence {
            out.set("confidence", confidence.clone());
        }
        out.set("score", self.score);
        out
    }
}

fn score(needle: &str, terms: &[&str], subject: &Text, text: &Text, kind: &Text) -> f64 {
    if terms.is_empty() {
        return 0.0;
    }
    // A separator that is not white space: a phrase cannot reach from one field into the next.
    let kind = kind.to_string_lossy();
    let bare = kind.strip_prefix("user:").unwrap_or(&kind);
    let hay = fold(&Text::from(format!(
        "{} | {} | {kind} {bare}",
        subject.to_string_lossy(),
        text.to_string_lossy(),
    )));
    let hay = hay.to_string_lossy();
    if hay.contains(needle) {
        return 3.0;
    }
    let matched = terms.iter().filter(|t| hay.contains(**t)).count();
    if matched == 0 {
        return 0.0;
    }
    if matched == terms.len() {
        return 2.0;
    }
    let share = f64::from(u32::try_from(matched).unwrap_or(u32::MAX))
        / f64::from(u32::try_from(terms.len()).unwrap_or(u32::MAX));
    ((1.0 + 0.5 * share) * 1e4).round() / 1e4
}

/// How many hits the caller asks for, from 1 to [`MAX_LIMIT`].
fn limit(raw: Option<&Value>) -> usize {
    let Some(&Value::Number(n)) = raw else {
        return DEFAULT_LIMIT;
    };
    if !n.is_finite() {
        return DEFAULT_LIMIT;
    }
    usize::try_from(crate::trunc_i64(n.floor()).max(1)).map_or(MAX_LIMIT, |n| n.min(MAX_LIMIT))
}

fn search<'a>(graph: &Graph, facts: impl Iterator<Item = &'a Fact>, query: &Object) -> Vec<Hit> {
    let needle = fold(query.text("query"));
    if needle.is_empty() {
        return Vec::new();
    }
    let needle = needle.to_string_lossy();
    let mut terms: Vec<&str> = Vec::new();
    for term in needle.split(' ').filter(|t| !t.is_empty()) {
        if !terms.contains(&term) {
            terms.push(term);
        }
    }
    // A filter that names no known kind matches nothing: dropping it would widen the answer.
    let kinds: Option<Vec<UserKind>> = match query.get("kinds") {
        Some(Value::Array(asked)) if !asked.is_empty() => Some(
            asked
                .iter()
                .filter_map(|k| normalize_kind(Some(k)))
                .collect(),
        ),
        _ => None,
    };
    let entities: HashMap<&Text, (&Text, &Text)> = graph
        .entities
        .iter()
        .map(|e| (e.id(), (e.kind(), e.name())))
        .collect();
    let none = Text::default();

    let mut hits = Vec::new();
    for fact in facts {
        if fact.status() != "active" || !trust_admits(fact.trust_label()) {
            continue;
        }
        let (kind, subject) = entities
            .get(fact.entity_id())
            .copied()
            .unwrap_or((&none, &none));
        if let Some(kinds) = &kinds
            && !kinds.iter().any(|k| kind == k.as_str())
        {
            continue;
        }
        let score = score(&needle, &terms, subject, fact.statement(), kind);
        if score <= 0.0 {
            continue;
        }
        hits.push(Hit {
            id: fact.id().clone(),
            kind: kind.clone(),
            subject: subject.clone(),
            text: fact.statement().clone(),
            trust: fact.trust_label().clone(),
            confidence: fact.0.get("confidence").cloned(),
            score,
        });
    }
    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| {
                b.ranked_confidence()
                    .partial_cmp(&a.ranked_confidence())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.id.utf16().cmp(b.id.utf16()))
    });
    hits.truncate(limit(query.get("limit")));
    hits
}

/// Ranks the facts of a graph against `{query, kinds?, limit?}` (`searchGraph`). `None`, a locked store, and a query
/// that is no object give no hits. Forgotten facts and blocked labels are never among them.
pub fn search_graph(graph: Option<&Graph>, query: &Value) -> Vec<Hit> {
    match (graph, query) {
        (Some(graph), Value::Object(query)) => search(graph, graph.facts.iter(), query),
        _ => Vec::new(),
    }
}

/// The answer to an agent's search (`agentRecall`): `{ok, hits}`, or `{ok, locked, hits, reason}` when it could not
/// look. `graph` is that of [`ops::store_of`] the view, `None` when personalization is off or the store is locked.
pub fn agent_recall(graph: Option<&Graph>, view: VaultScope, query: &Value) -> Object {
    let mut out = Object::new().with("ok", true);
    let Some(graph) = graph.filter(|g| g.which() == ops::store_of(view)) else {
        out.set("locked", true);
        out.set("hits", Value::Array(Vec::new()));
        out.set("reason", LOCKED_READ_REASON);
        return out;
    };
    let hits = match query {
        Value::Object(query) => search(graph, ops::visible_facts(graph, view), query),
        _ => Vec::new(),
    };
    let hits = hits.iter().map(|h| Value::Object(h.to_object())).collect();
    out.set("hits", Value::Array(hits));
    out
}

/// A vetted write (`KgWrite`): exactly what is stored.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Write {
    /// The kind of the node.
    pub kind: UserKind,
    /// The name of the node, trimmed.
    pub subject: Text,
    /// The sentence, trimmed.
    pub text: Text,
    /// From 0 to 1.
    pub confidence: Option<f64>,
    /// A node to attach to.
    pub entity: Option<Text>,
}

impl Write {
    /// The JSON of `KgWrite`.
    pub fn to_object(&self) -> Object {
        let mut out = Object::new()
            .with("kind", self.kind.as_str())
            .with("subject", self.subject.clone())
            .with("text", self.text.clone());
        if let Some(confidence) = self.confidence {
            out.set("confidence", confidence);
        }
        if let Some(entity) = &self.entity {
            out.set("entity", entity.clone());
        }
        out
    }
}

/// What the caller knows about a write, never what the agent says.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the context of `vetAgentWrite`")]
pub struct WriteContext<'a> {
    /// The label of the source, from provenance.
    pub trust: &'a str,
    /// Whether the store is unlocked.
    pub unlocked: bool,
    /// The compartment.
    pub scope: &'a str,
}

/// Checks an agent's proposed fact before it reaches the store (`vetAgentWrite`): lock, trust and compartment first,
/// then its shape.
///
/// # Errors
/// The refusal, written for the model.
pub fn vet_agent_write(input: &Value, context: WriteContext<'_>) -> Result<Write, String> {
    if !context.unlocked {
        return Err(LOCKED_WRITE_REASON.to_owned());
    }
    let Some(trust) = TrustLabel::parse(context.trust) else {
        return Err(
            "Not stored (fail-closed): the source trust label for this fact is missing or unrecognized, so its \
             provenance cannot be verified. Nothing was written."
                .to_owned(),
        );
    };
    if trust.blocked() {
        let trust = trust.as_str();
        return Err(format!(
            "Not stored: the source of this fact is {trust}, and {trust} content can never be promoted into durable \
             memory without human review. Nothing was written."
        ));
    }
    match Scope::parse(context.scope) {
        None => {
            return Err(
                "Not stored (fail-closed): the target compartment is unknown, so there is no safe store to write to. \
                 Nothing was written."
                    .to_owned(),
            );
        }
        Some(Scope::Cui) => {
            return Err(
                "Not stored: CUI-scoped facts are heightened-handling data and must be added by the user in the \
                 Knowledge panel, never by an agent. Nothing was written."
                    .to_owned(),
            );
        }
        Some(Scope::Work | Scope::Personal) => {}
    }

    let Value::Object(input) = input else {
        return Err(
            "Not stored: expected an object with `kind`, `subject` and `text`. Nothing was written."
                .to_owned(),
        );
    };
    let Some(kind) = normalize_kind(input.get("kind")) else {
        let kinds = UserKind::ALL.map(UserKind::as_str).join(", ");
        return Err(format!(
            "Not stored: `kind` must be one of {kinds} (the bare form, for example \"preference\", also works). \
             Nothing was written."
        ));
    };
    let subject = trim(input.text("subject"));
    if subject.is_empty() {
        return Err(
            "Not stored: `subject` is empty. Give the short thing this fact is about.".to_owned(),
        );
    }
    let length = subject.len_utf16();
    if length > MAX_SUBJECT_CHARS {
        return Err(format!(
            "Not stored: `subject` is {length} characters, over the {MAX_SUBJECT_CHARS} limit. It should be a short \
             noun phrase, not a sentence."
        ));
    }
    let text = trim(input.text("text"));
    if text.is_empty() {
        return Err("Not stored: `text` is empty. State the fact in one sentence.".to_owned());
    }
    let length = text.len_utf16();
    if length > MAX_TEXT_CHARS {
        return Err(format!(
            "Not stored: `text` is {length} characters, over the {MAX_TEXT_CHARS} limit. Store ONE durable fact per \
             call instead of a transcript."
        ));
    }
    let confidence = match input.get("confidence") {
        None | Some(Value::Null) => None,
        Some(&Value::Number(n)) if n.is_finite() => Some(n.clamp(0.0, 1.0)),
        Some(_) => {
            return Err(
                "Not stored: `confidence` must be a number between 0 and 1 when provided."
                    .to_owned(),
            );
        }
    };
    let entity = trim(input.text("entity"));
    if entity.len_utf16() > MAX_SUBJECT_CHARS {
        return Err(format!(
            "Not stored: `entity` is over the {MAX_SUBJECT_CHARS} character limit."
        ));
    }
    Ok(Write {
        kind,
        subject,
        text,
        confidence,
        entity: (!entity.is_empty()).then_some(entity),
    })
}

/// `{ok: false, refused}` for a write that failed after it was vetted. `why` must hold no stored text.
pub fn not_stored(why: &dyn std::fmt::Display) -> Object {
    Object::new()
        .with("ok", false)
        .with("refused", format!("Not stored: {why}"))
}

/// Vets and adds an agent's fact (`agentRetain`): `{ok, id}` or `{ok: false, locked?, refused}`. `graph` is that of
/// [`ops::store_of`] the view, `None` when personalization is off or the store is locked; the caller writes it when
/// it changed.
///
/// The label is `untrusted`, made stricter by the `sourceTrust` the memory tool posts (the label of what its session
/// was shown, ADR-0590); a posted word can never make it `trusted`.
pub fn agent_retain(graph: Option<&mut Graph>, view: VaultScope, input: &Value) -> Object {
    let scope = ops::write_scope(view);
    let graph = graph.filter(|g| g.which() == ops::store_of(view));
    let posted = match input {
        Value::Object(o) => o.get("sourceTrust"),
        _ => None,
    };
    let trust = most_severe(
        posted.map(|v| match v {
            Value::String(s) => s.as_str(),
            _ => None,
        }),
        TrustLabel::Untrusted,
    );
    let vetted = vet_agent_write(
        input,
        WriteContext {
            trust: trust.as_str(),
            unlocked: graph.is_some(),
            scope: scope.as_str(),
        },
    );
    let Some(graph) = graph else {
        return Object::new().with("ok", false).with("locked", true).with(
            "refused",
            vetted
                .err()
                .unwrap_or_else(|| LOCKED_WRITE_REASON.to_owned()),
        );
    };
    let write = match vetted {
        Ok(write) => write,
        Err(reason) => return Object::new().with("ok", false).with("refused", reason),
    };
    if let Err(e) = ops::check_scope(graph, scope) {
        return not_stored(&e);
    }
    // A node that is named is used only when it is there; else the fact would have none.
    let known = write
        .entity
        .filter(|id| graph.entities.iter().any(|e| e.id() == id));
    let entity = known.unwrap_or_else(|| {
        ops::upsert_entity(
            graph,
            &write.subject,
            write.kind,
            TrustLabel::Untrusted,
            1.0,
        )
    });
    let added = ops::add_fact(
        graph,
        NewFact {
            entity_id: &entity,
            statement: &write.text,
            trust: TrustLabel::Untrusted,
            scope,
            confidence: write.confidence,
            session_id: None,
            run_id: None,
        },
    );
    match added {
        Ok(id) => Object::new().with("ok", true).with("id", id),
        Err(e) => not_stored(&e),
    }
}
