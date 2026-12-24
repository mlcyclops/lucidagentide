// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Records and the merge. Fact ids are device-local Snowflakes, so identity across devices is by content: a
//! `sync_id` hashes the entity (name, kind), the normalized statement and the scope. The merge is
//! last-writer-wins per `sync_id` by `at`, a tie goes to the tombstone ("forgotten" or "removed"), so the result
//! is the same whatever order records arrive in. CUI never syncs: a `cui` fact is never exported or imported.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::crypto;
use crate::error::{Error, Result};
use crate::local::{Exported, State};
use crate::store::{Entity, Fact, Graph, Link};
use crate::util::{parse_iso_ms, sha256_hex};

pub(crate) const ACTIVE: &str = "active";
pub(crate) const FORGOTTEN: &str = "forgotten";
pub(crate) const REMOVED: &str = "removed";
const FACT_T: &str = "kg.fact";
const LINK_T: &str = "kg.link";
/// The scopes that sync. `cui` never does; an unknown scope is not guessed at.
const SYNC_SCOPES: [&str; 2] = ["work", "personal"];

// ---- identity by content ----

/// Trim and collapse every run of whitespace to one space.
pub(crate) fn normalize_statement(statement: &str) -> String {
    statement.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_name(name: &str) -> String {
    name.trim().to_lowercase()
}

/// First 32 hex of SHA-256(`fact\0` name `\0` kind `\0` statement `\0` scope), name trimmed and lowercased,
/// statement normalized.
pub(crate) fn fact_sync_id(name: &str, kind: &str, statement: &str, scope: &str) -> String {
    let input = format!(
        "fact\0{}\0{kind}\0{}\0{scope}",
        normalize_name(name),
        normalize_statement(statement)
    );
    sha256_hex(input.as_bytes())[..32].to_owned()
}

/// First 32 hex of SHA-256(`link\0` from name `\0` from kind `\0` to name `\0` to kind `\0` relation).
pub(crate) fn link_sync_id(from: &EntityRef, to: &EntityRef, relation: &str) -> String {
    let input = format!(
        "link\0{}\0{}\0{}\0{}\0{relation}",
        normalize_name(&from.name),
        from.kind,
        normalize_name(&to.name),
        to.kind
    );
    sha256_hex(input.as_bytes())[..32].to_owned()
}

// ---- records ----

/// The entity a record refers to, with what `upsertEntity` needs to create it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct EntityRef {
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) trust_label: Value,
    pub(crate) confidence: Value,
    pub(crate) created_at: String,
}

impl From<&Entity> for EntityRef {
    fn from(e: &Entity) -> Self {
        Self {
            name: e.name.clone(),
            kind: e.kind.clone(),
            trust_label: e.trust_label.clone(),
            confidence: e.confidence.clone(),
            created_at: e.created_at.clone(),
        }
    }
}

/// `kg.fact`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct FactRecord {
    pub(crate) t: String,
    pub(crate) sync_id: String,
    pub(crate) entity: EntityRef,
    pub(crate) statement: String,
    pub(crate) scope: String,
    pub(crate) trust_label: Value,
    pub(crate) confidence: Value,
    pub(crate) status: String,
    pub(crate) promoted_at: String,
    pub(crate) at: String,
    pub(crate) origin_device: String,
}

impl FactRecord {
    fn valid(&self) -> bool {
        self.t == FACT_T
            && SYNC_SCOPES.contains(&self.scope.as_str())
            && (self.status == ACTIVE || self.status == FORGOTTEN)
            && self.sync_id == fact_sync_id(&self.entity.name, &self.entity.kind, &self.statement, &self.scope)
    }
}

/// `kg.link`. Its endpoints carry the entity fields so a missing entity can be created.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LinkRecord {
    pub(crate) t: String,
    pub(crate) sync_id: String,
    pub(crate) from: EntityRef,
    pub(crate) to: EntityRef,
    pub(crate) relation: String,
    pub(crate) created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) removed: Option<bool>,
    pub(crate) at: String,
}

impl LinkRecord {
    fn status(&self) -> &'static str {
        if self.removed == Some(true) { REMOVED } else { ACTIVE }
    }

    fn valid(&self) -> bool {
        self.t == LINK_T && self.sync_id == link_sync_id(&self.from, &self.to, &self.relation)
    }
}

/// One record of a segment.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub(crate) enum Record {
    Fact(FactRecord),
    Link(LinkRecord),
}

/// The plaintext of a segment: `{"records": [...]}`.
pub(crate) fn encode_payload(records: &[Record]) -> Result<Vec<u8>> {
    serde_json::to_vec(&json!({ "records": records })).map_err(|e| Error::msg(format!("records encode: {e}")))
}

/// Parses a segment's plaintext. Records of a type this build does not know, or that fail their checks (a
/// `sync_id` that is not their content's, a CUI or unknown scope), are skipped.
pub(crate) fn decode_payload(bytes: &[u8]) -> Result<Vec<Record>> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| Error::msg("a segment's records are not JSON"))?;
    let list = value
        .get("records")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::msg("a segment has no records list"))?;
    let mut out = Vec::with_capacity(list.len());
    for raw in list {
        match raw.get("t").and_then(Value::as_str) {
            Some(FACT_T) => {
                if let Ok(fact) = serde_json::from_value::<FactRecord>(raw.clone())
                    && fact.valid()
                {
                    out.push(Record::Fact(fact));
                }
            }
            Some(LINK_T) => {
                if let Ok(link) = serde_json::from_value::<LinkRecord>(raw.clone())
                    && link.valid()
                {
                    out.push(Record::Link(link));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

// ---- last writer wins ----

fn is_tombstone(status: &str) -> bool {
    status == FORGOTTEN || status == REMOVED
}

fn compare_at(left: &str, right: &str) -> Ordering {
    match (parse_iso_ms(left), parse_iso_ms(right)) {
        (Some(left_ms), Some(right_ms)) => left_ms.cmp(&right_ms),
        _ => left.cmp(right),
    }
}

/// Does `(status, at)` `candidate` replace `current`? Later `at` wins; on a tie the tombstone wins.
pub(crate) fn wins(candidate: (&str, &str), current: (&str, &str)) -> bool {
    match compare_at(candidate.1, current.1) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => is_tombstone(candidate.0) && !is_tombstone(current.0),
    }
}

// ---- the local graph by sync_id ----

/// The copies of one fact in the store (the same content may have been told twice).
struct LocalFact<'a> {
    entity: &'a Entity,
    /// The copy that speaks for the group: an active one if any, else the earliest.
    fact: &'a Fact,
    indices: Vec<usize>,
    active: bool,
}

impl LocalFact<'_> {
    fn status(&self) -> &'static str {
        if self.active { ACTIVE } else { FORGOTTEN }
    }
}

fn entities_by_id(graph: &Graph) -> BTreeMap<&str, &Entity> {
    graph.entities.iter().map(|e| (e.id.as_str(), e)).collect()
}

/// Every syncable fact (scope `work` or `personal`, entity present), grouped by `sync_id`.
fn local_facts(graph: &Graph) -> BTreeMap<String, LocalFact<'_>> {
    let entities = entities_by_id(graph);
    let mut out: BTreeMap<String, LocalFact<'_>> = BTreeMap::new();
    for (index, fact) in graph.facts.iter().enumerate() {
        if !SYNC_SCOPES.contains(&fact.scope.as_str()) {
            continue;
        }
        let Some(entity) = entities.get(fact.entity_id.as_str()).copied() else {
            continue;
        };
        let sid = fact_sync_id(&entity.name, &entity.kind, &fact.statement, &fact.scope);
        let active = fact.status == ACTIVE;
        match out.get_mut(&sid) {
            Some(group) => {
                group.indices.push(index);
                let better = if active == group.active {
                    compare_at(&fact.promoted_at, &group.fact.promoted_at) == Ordering::Less
                } else {
                    active
                };
                if better {
                    group.fact = fact;
                    group.entity = entity;
                }
                group.active |= active;
            }
            None => {
                out.insert(
                    sid,
                    LocalFact {
                        entity,
                        fact,
                        indices: vec![index],
                        active,
                    },
                );
            }
        }
    }
    out
}

/// What a link says, by content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct LinkContent {
    from: EntityRef,
    to: EntityRef,
    relation: String,
    created_at: String,
}

impl LinkContent {
    fn record(&self, sync_id: &str, status: &str, at: &str) -> LinkRecord {
        LinkRecord {
            t: LINK_T.to_owned(),
            sync_id: sync_id.to_owned(),
            from: self.from.clone(),
            to: self.to.clone(),
            relation: self.relation.clone(),
            created_at: self.created_at.clone(),
            removed: (status == REMOVED).then_some(true),
            at: at.to_owned(),
        }
    }

    fn memo(&self) -> Option<Value> {
        serde_json::to_value(self).ok()
    }
}

/// Every link whose two entities are present, by `sync_id`, with the indices of its copies.
fn local_links(graph: &Graph) -> BTreeMap<String, (LinkContent, Vec<usize>)> {
    let entities = entities_by_id(graph);
    let mut out: BTreeMap<String, (LinkContent, Vec<usize>)> = BTreeMap::new();
    for (index, link) in graph.links.iter().enumerate() {
        let (Some(from), Some(to)) = (
            entities.get(link.from_entity_id.as_str()),
            entities.get(link.to_entity_id.as_str()),
        ) else {
            continue;
        };
        let content = LinkContent {
            from: EntityRef::from(*from),
            to: EntityRef::from(*to),
            relation: link.relation.clone(),
            created_at: link.created_at.clone(),
        };
        let sid = link_sync_id(&content.from, &content.to, &content.relation);
        out.entry(sid).or_insert_with(|| (content, Vec::new())).1.push(index);
    }
    out
}

// ---- export ----

/// What one export would send, and the state entries it settles.
#[derive(Debug, Default)]
pub(crate) struct ExportPlan {
    pub(crate) records: Vec<Record>,
    pub(crate) updates: Vec<(String, Exported)>,
}

impl ExportPlan {
    /// Records the plan in `state.exported`.
    pub(crate) fn settle(&self, state: &mut State) {
        for (sid, exported) in &self.updates {
            state.exported.insert(sid.clone(), exported.clone());
        }
    }
}

/// Every syncable fact and link whose status differs from what this device last exported (all of them on the
/// first run), plus links that disappeared from the store since. `at` is the fact's `promoted_at` (or the link's
/// `created_at`) the first time, and `now` for a later status change (the forget time).
pub(crate) fn plan_export(graph: &Graph, state: &State, device: &str, now: &str) -> ExportPlan {
    let mut plan = ExportPlan::default();
    for (sid, local) in local_facts(graph) {
        let status = local.status();
        let previous = state.exported.get(&sid);
        if previous.is_some_and(|p| p.status == status) {
            continue;
        }
        let at = if status == ACTIVE && previous.is_none() {
            local.fact.promoted_at.clone()
        } else {
            now.to_owned()
        };
        plan.records.push(Record::Fact(FactRecord {
            t: FACT_T.to_owned(),
            sync_id: sid.clone(),
            entity: EntityRef::from(local.entity),
            statement: local.fact.statement.clone(),
            scope: local.fact.scope.clone(),
            trust_label: local.fact.trust_label.clone(),
            confidence: local.fact.confidence.clone(),
            status: status.to_owned(),
            promoted_at: local.fact.promoted_at.clone(),
            at: at.clone(),
            origin_device: device.to_owned(),
        }));
        plan.updates.push((
            sid,
            Exported {
                status: status.to_owned(),
                at,
                link: None,
            },
        ));
    }
    let links = local_links(graph);
    for (sid, (content, _)) in &links {
        let previous = state.exported.get(sid);
        if previous.is_some_and(|p| p.status == ACTIVE) {
            continue;
        }
        let at = if previous.is_none() {
            content.created_at.clone()
        } else {
            now.to_owned()
        };
        plan.records.push(Record::Link(content.record(sid, ACTIVE, &at)));
        plan.updates.push((
            sid.clone(),
            Exported {
                status: ACTIVE.to_owned(),
                at,
                link: content.memo(),
            },
        ));
    }
    for (sid, previous) in &state.exported {
        if previous.status != ACTIVE || links.contains_key(sid) {
            continue;
        }
        let Some(content) = previous
            .link
            .as_ref()
            .and_then(|memo| serde_json::from_value::<LinkContent>(memo.clone()).ok())
        else {
            continue;
        };
        plan.records.push(Record::Link(content.record(sid, REMOVED, now)));
        plan.updates.push((
            sid.clone(),
            Exported {
                status: REMOVED.to_owned(),
                at: now.to_owned(),
                link: previous.link.clone(),
            },
        ));
    }
    plan
}

// ---- import ----

/// Snowflake-shaped ids, as `@oh-my-pi/pi-utils`' `Snowflake.next()`: 16 hex of
/// `(ms since 2015-01-01) << 22 | seq`, the 22-bit sequence starting at a random value.
#[derive(Debug)]
pub(crate) struct Snowflake {
    seq: u32,
}

const SNOWFLAKE_EPOCH: i64 = 1_420_070_400_000;
const MAX_SEQ: u32 = 0x3f_ffff;
const MAX_DT: i64 = (1 << 42) - 1;

impl Snowflake {
    /// A source with a random starting sequence.
    pub(crate) fn new() -> Result<Self> {
        Ok(Self {
            seq: u32::from_le_bytes(crypto::random::<4>()?) & MAX_SEQ,
        })
    }

    /// The next id at `now_ms`.
    pub(crate) fn next(&mut self, now_ms: i64) -> String {
        self.seq = (self.seq + 1) & MAX_SEQ;
        let dt = u64::try_from((now_ms - SNOWFLAKE_EPOCH).clamp(0, MAX_DT)).unwrap_or(0);
        format!("{:016x}", (dt << 22) | u64::from(self.seq))
    }
}

/// A fact the merge adds, for the dry-run list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AddedFact {
    pub(crate) kind: String,
    pub(crate) entity: String,
    pub(crate) statement: String,
}

/// What a merge changed.
#[derive(Debug, Default)]
pub(crate) struct MergeReport {
    /// New active facts.
    pub(crate) added: Vec<AddedFact>,
    /// New facts that arrive already forgotten (kept, so a stale copy cannot bring them back).
    pub(crate) added_forgotten: usize,
    /// Local facts another device forgot.
    pub(crate) forgotten: usize,
    /// Local forgotten facts another device made active again.
    pub(crate) restored: usize,
    pub(crate) links_added: usize,
    pub(crate) links_removed: usize,
    pub(crate) entities_added: usize,
}

impl MergeReport {
    /// Does the store change?
    pub(crate) fn changes_graph(&self) -> bool {
        self.changes() > 0
    }

    /// How many items change.
    pub(crate) fn changes(&self) -> usize {
        self.added.len()
            + self.added_forgotten
            + self.forgotten
            + self.restored
            + self.links_added
            + self.links_removed
            + self.entities_added
    }
}

/// The ids and time a merge stamps new items with.
pub(crate) struct Stamp<'a> {
    pub(crate) ids: &'a mut Snowflake,
    pub(crate) now_ms: i64,
}

fn upsert_entity(graph: &mut Graph, wanted: &EntityRef, stamp: &mut Stamp<'_>, report: &mut MergeReport) -> String {
    if let Some(found) = graph
        .entities
        .iter()
        .find(|e| e.name == wanted.name && e.kind == wanted.kind)
    {
        return found.id.clone();
    }
    let id = stamp.ids.next(stamp.now_ms);
    graph.entities.push(Entity {
        id: id.clone(),
        name: wanted.name.clone(),
        kind: wanted.kind.clone(),
        trust_label: wanted.trust_label.clone(),
        confidence: wanted.confidence.clone(),
        created_at: wanted.created_at.clone(),
        extra: Map::new(),
    });
    report.entities_added += 1;
    id
}

fn remember(state: &mut State, sid: &str, status: &str, at: &str, link: Option<Value>) {
    state.exported.insert(
        sid.to_owned(),
        Exported {
            status: status.to_owned(),
            at: at.to_owned(),
            link,
        },
    );
    state.known.insert(sid.to_owned(), true);
}

/// Reduces records to one winner per `sync_id`.
fn winners(records: Vec<Record>) -> (BTreeMap<String, FactRecord>, BTreeMap<String, LinkRecord>) {
    let mut facts: BTreeMap<String, FactRecord> = BTreeMap::new();
    let mut links: BTreeMap<String, LinkRecord> = BTreeMap::new();
    for record in records {
        match record {
            Record::Fact(fact) => {
                let replace = facts
                    .get(&fact.sync_id)
                    .is_none_or(|current| wins((&fact.status, &fact.at), (&current.status, &current.at)));
                if replace {
                    facts.insert(fact.sync_id.clone(), fact);
                }
            }
            Record::Link(link) => {
                let replace = links
                    .get(&link.sync_id)
                    .is_none_or(|current| wins((link.status(), &link.at), (current.status(), &current.at)));
                if replace {
                    links.insert(link.sync_id.clone(), link);
                }
            }
        }
    }
    (facts, links)
}

/// Merges verified records into the graph and the state: last writer wins per `sync_id`. A missing entity is
/// created by (name, kind) as `upsertEntity` does; a new fact keeps its statement, scope, trust label,
/// confidence, `promoted_at` and status; an existing fact only changes status. Applied ids are remembered in
/// `state.known` and `state.exported` so they are not exported again as this device's.
pub(crate) fn merge(graph: &mut Graph, state: &mut State, records: Vec<Record>, stamp: &mut Stamp<'_>) -> MergeReport {
    let mut report = MergeReport::default();
    let (facts, links) = winners(records);
    merge_facts(graph, state, facts, stamp, &mut report);
    merge_links(graph, state, links, stamp, &mut report);
    report
}

fn merge_facts(
    graph: &mut Graph,
    state: &mut State,
    facts: BTreeMap<String, FactRecord>,
    stamp: &mut Stamp<'_>,
    report: &mut MergeReport,
) {
    let local: BTreeMap<String, (Vec<usize>, &'static str, String)> = local_facts(graph)
        .into_iter()
        .map(|(sid, group)| {
            let status = group.status();
            (sid, (group.indices, status, group.fact.promoted_at.clone()))
        })
        .collect();
    for (sid, fact) in facts {
        let incoming = (fact.status.as_str(), fact.at.as_str());
        if let Some((indices, local_status, promoted_at)) = local.get(&sid) {
            let won = match state.exported.get(&sid) {
                Some(current) => wins(incoming, (&current.status, &current.at)),
                None => wins(incoming, (local_status, promoted_at)),
            };
            if !won {
                continue;
            }
            if fact.status != *local_status {
                for &index in indices {
                    graph.facts[index].status.clone_from(&fact.status);
                }
                if fact.status == FORGOTTEN {
                    report.forgotten += 1;
                } else {
                    report.restored += 1;
                }
            }
            remember(state, &sid, &fact.status, &fact.at, None);
            continue;
        }
        if let Some(current) = state.exported.get(&sid)
            && !wins(incoming, (&current.status, &current.at))
        {
            continue;
        }
        let entity_id = upsert_entity(graph, &fact.entity, stamp, report);
        if fact.status == ACTIVE {
            report.added.push(AddedFact {
                kind: fact.entity.kind.clone(),
                entity: fact.entity.name.clone(),
                statement: fact.statement.clone(),
            });
        } else {
            report.added_forgotten += 1;
        }
        remember(state, &sid, &fact.status, &fact.at, None);
        graph.facts.push(Fact {
            id: stamp.ids.next(stamp.now_ms),
            entity_id,
            statement: fact.statement,
            scope: fact.scope,
            trust_label: fact.trust_label,
            confidence: fact.confidence,
            status: fact.status,
            promoted_at: fact.promoted_at,
            extra: Map::new(),
        });
    }
}

fn merge_links(
    graph: &mut Graph,
    state: &mut State,
    links: BTreeMap<String, LinkRecord>,
    stamp: &mut Stamp<'_>,
    report: &mut MergeReport,
) {
    let present = local_links(graph);
    let mut doomed: BTreeSet<usize> = BTreeSet::new();
    for (sid, link) in links {
        let status = link.status();
        let incoming = (status, link.at.as_str());
        let here = present.get(&sid);
        let won = match (state.exported.get(&sid), here) {
            (Some(current), _) => wins(incoming, (&current.status, &current.at)),
            (None, Some((content, _))) => wins(incoming, (ACTIVE, &content.created_at)),
            (None, None) => true,
        };
        if !won {
            continue;
        }
        match (status == REMOVED, here) {
            (true, Some((_, indices))) => {
                doomed.extend(indices.iter().copied());
                report.links_removed += 1;
            }
            (false, None) => {
                let from = upsert_entity(graph, &link.from, stamp, report);
                let to = upsert_entity(graph, &link.to, stamp, report);
                let id = stamp.ids.next(stamp.now_ms);
                graph.links.push(Link {
                    id,
                    from_entity_id: from,
                    to_entity_id: to,
                    relation: link.relation.clone(),
                    created_at: link.created_at.clone(),
                    extra: Map::new(),
                });
                report.links_added += 1;
            }
            _ => {}
        }
        let content = LinkContent {
            from: link.from,
            to: link.to,
            relation: link.relation,
            created_at: link.created_at,
        };
        remember(state, &sid, status, &link.at, content.memo());
    }
    if !doomed.is_empty() {
        let mut index = 0;
        graph.links.retain(|_| {
            let keep = !doomed.contains(&index);
            index += 1;
            keep
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(id: &str, name: &str, kind: &str) -> Entity {
        Entity {
            id: id.to_owned(),
            name: name.to_owned(),
            kind: kind.to_owned(),
            trust_label: json!("trusted"),
            confidence: json!(1),
            created_at: "2026-01-01T00:00:00.000Z".to_owned(),
            extra: Map::new(),
        }
    }

    fn fact(id: &str, entity_id: &str, statement: &str, scope: &str, status: &str, promoted_at: &str) -> Fact {
        Fact {
            id: id.to_owned(),
            entity_id: entity_id.to_owned(),
            statement: statement.to_owned(),
            scope: scope.to_owned(),
            trust_label: json!("trusted"),
            confidence: json!(1),
            status: status.to_owned(),
            promoted_at: promoted_at.to_owned(),
            extra: Map::new(),
        }
    }

    fn graph(facts: Vec<Fact>) -> Graph {
        Graph {
            entities: vec![entity("e1", "Rust", "user:skill"), entity("e2", "LUCID", "user:goal")],
            facts,
            ..Graph::default()
        }
    }

    const T1: &str = "2026-01-01T00:00:00.000Z";
    const T2: &str = "2026-02-01T00:00:00.000Z";
    const T3: &str = "2026-03-01T00:00:00.000Z";

    fn stamp_merge(graph: &mut Graph, state: &mut State, records: Vec<Record>) -> MergeReport {
        let mut ids = Snowflake::new().unwrap();
        merge(graph, state, records, &mut Stamp { ids: &mut ids, now_ms: 1_766_484_900_123 })
    }

    #[test]
    fn sync_id_normalizes_name_case_and_statement_whitespace() {
        let a = fact_sync_id("  Rust ", "user:skill", " Writes   Rust\tdaily ", "work");
        assert_eq!(a, fact_sync_id("rust", "user:skill", "Writes Rust daily", "work"));
        assert_eq!(a.len(), 32);
        assert_ne!(a, fact_sync_id("rust", "user:skill", "writes rust daily", "work"), "statement case matters");
        assert_ne!(a, fact_sync_id("rust", "user:goal", "Writes Rust daily", "work"));
        assert_ne!(a, fact_sync_id("rust", "user:skill", "Writes Rust daily", "personal"));
        // sha256("fact\0rust\0user:skill\0Writes Rust daily\0work"), first 32 hex.
        assert_eq!(a, sha256_hex(b"fact\0rust\0user:skill\0Writes Rust daily\0work")[..32]);
    }

    #[test]
    fn lww_later_wins_and_a_tie_goes_to_the_tombstone() {
        assert!(wins((ACTIVE, T2), (FORGOTTEN, T1)));
        assert!(!wins((ACTIVE, T1), (FORGOTTEN, T2)));
        assert!(wins((FORGOTTEN, T1), (ACTIVE, T1)));
        assert!(!wins((ACTIVE, T1), (FORGOTTEN, T1)));
        assert!(!wins((ACTIVE, T1), (ACTIVE, T1)));
        assert!(wins((REMOVED, "2026-01-01T00:00:00Z"), (ACTIVE, T1)), "the same instant in two spellings is a tie");
    }

    #[test]
    fn cui_facts_are_never_exported_or_imported() {
        let g = graph(vec![
            fact("f1", "e1", "Writes Rust", "work", ACTIVE, T1),
            fact("f2", "e1", "Secret program detail", "cui", ACTIVE, T1),
        ]);
        let plan = plan_export(&g, &State::default(), "dev", T3);
        assert_eq!(plan.records.len(), 1);
        let text = String::from_utf8(encode_payload(&plan.records).unwrap()).unwrap();
        assert!(!text.contains("Secret program detail"));
        // A CUI record that reaches a reader anyway is dropped at decode.
        let mut cui = match plan.records[0].clone() {
            Record::Fact(f) => f,
            Record::Link(_) => unreachable!("a fact"),
        };
        cui.scope = "cui".to_owned();
        cui.sync_id = fact_sync_id(&cui.entity.name, &cui.entity.kind, &cui.statement, "cui");
        let payload = encode_payload(&[Record::Fact(cui)]).unwrap();
        assert_eq!(decode_payload(&payload).unwrap().len(), 0);
    }

    #[test]
    fn export_sends_only_changes_and_stamps_the_forget_time() {
        let mut g = graph(vec![fact("f1", "e1", "Writes Rust", "work", ACTIVE, T1)]);
        let mut state = State::default();
        let first = plan_export(&g, &state, "dev", T2);
        assert_eq!(first.records.len(), 1);
        first.settle(&mut state);
        assert_eq!(state.exported.values().next().unwrap().at, T1, "first export: at = promoted_at");
        assert!(plan_export(&g, &state, "dev", T2).records.is_empty(), "nothing changed");
        g.facts[0].status = FORGOTTEN.to_owned();
        let second = plan_export(&g, &state, "dev", T3);
        assert_eq!(second.records.len(), 1);
        assert_eq!(state_at(&second), T3, "a forget is stamped with the time it is first seen");
    }

    fn state_at(plan: &ExportPlan) -> &str {
        &plan.updates[0].1.at
    }

    #[test]
    fn a_tampered_sync_id_is_dropped_at_decode() {
        let g = graph(vec![fact("f1", "e1", "Writes Rust", "work", ACTIVE, T1)]);
        let mut value = serde_json::to_value(&plan_export(&g, &State::default(), "dev", T2).records).unwrap();
        value[0]["statement"] = json!("Something else");
        let payload = serde_json::to_vec(&json!({ "records": value })).unwrap();
        assert_eq!(decode_payload(&payload).unwrap().len(), 0);
    }

    #[test]
    fn merge_adds_new_facts_once_and_applies_forgets_by_lww() {
        // Device B's view: Rust fact active (promoted T1), plus a shared LUCID fact.
        let mut b = graph(vec![
            fact("b1", "e1", "Writes   Rust", "work", ACTIVE, T1),
            fact("b2", "e2", "Ship v0", "work", ACTIVE, T1),
        ]);
        let mut b_state = State::default();
        plan_export(&b, &b_state, "B", T1).settle(&mut b_state);
        // Device A forgot the Rust fact at T2, shares LUCID, and has a new Keyboard fact.
        let mut a = graph(vec![
            fact("a1", "e1", "Writes Rust", "work", FORGOTTEN, T1),
            fact("a2", "e2", "Ship v0", "work", ACTIVE, T1),
        ]);
        a.entities.push(entity("e3", "Keyboard", "user:preference"));
        a.facts.push(fact("a3", "e3", "Uses a split keyboard", "personal", ACTIVE, T1));
        let from_a = plan_export(&a, &State::default(), "A", T2).records;

        let report = stamp_merge(&mut b, &mut b_state, from_a.clone());
        assert_eq!(report.added.len(), 1);
        assert_eq!(report.added[0].statement, "Uses a split keyboard");
        assert_eq!(report.forgotten, 1);
        assert_eq!(b.facts.len(), 3, "the shared fact is not duplicated");
        assert_eq!(b.facts[0].status, FORGOTTEN);
        assert_eq!(b.entities.len(), 3);
        assert!(plan_export(&b, &b_state, "B", T3).records.is_empty(), "imports are not re-exported");

        // Applying the same records again changes nothing (idempotent).
        let again = stamp_merge(&mut b, &mut b_state, from_a);
        assert!(!again.changes_graph());

        // A stale "active" from an older time does not bring the forgotten fact back.
        let stale = plan_export(&graph(vec![fact("x", "e1", "Writes Rust", "work", ACTIVE, T1)]), &State::default(), "C", T1).records;
        let report = stamp_merge(&mut b, &mut b_state, stale);
        assert!(!report.changes_graph());
        assert_eq!(b.facts[0].status, FORGOTTEN);
    }

    #[test]
    fn merge_order_does_not_matter() {
        let forget = plan_export(&graph(vec![fact("x", "e1", "Writes Rust", "work", FORGOTTEN, T1)]), &State::default(), "A", T2).records;
        let active = plan_export(&graph(vec![fact("y", "e1", "Writes Rust", "work", ACTIVE, T1)]), &State::default(), "B", T1).records;
        let mut one = Graph::default();
        let mut two = Graph::default();
        stamp_merge(&mut one, &mut State::default(), [forget.clone(), active.clone()].concat());
        stamp_merge(&mut two, &mut State::default(), [active, forget].concat());
        assert_eq!(one.facts.len(), 1);
        assert_eq!(one.facts[0].status, FORGOTTEN);
        assert_eq!(two.facts[0].status, FORGOTTEN);
    }

    #[test]
    fn links_sync_and_removals_propagate() {
        let mut a = graph(Vec::new());
        a.links.push(Link {
            id: "l1".to_owned(),
            from_entity_id: "e1".to_owned(),
            to_entity_id: "e2".to_owned(),
            relation: "used_for".to_owned(),
            created_at: T1.to_owned(),
            extra: Map::new(),
        });
        let mut a_state = State::default();
        let plan = plan_export(&a, &a_state, "A", T1);
        plan.settle(&mut a_state);
        let mut b = Graph::default();
        let mut b_state = State::default();
        let report = stamp_merge(&mut b, &mut b_state, plan.records);
        assert_eq!(report.links_added, 1);
        assert_eq!(b.entities.len(), 2, "both endpoints are created");
        a.links.clear();
        let removal = plan_export(&a, &a_state, "A", T2);
        assert_eq!(removal.records.len(), 1);
        let report = stamp_merge(&mut b, &mut b_state, removal.records);
        assert_eq!(report.links_removed, 1);
        assert_eq!(b.links.len(), 0);
    }

    #[test]
    fn snowflakes_have_the_ts_shape_and_increase() {
        let mut ids = Snowflake::new().unwrap();
        let a = ids.next(1_766_484_900_123);
        let b = ids.next(1_766_484_900_123);
        assert_eq!(a.len(), 16);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_ne!(a, b);
        let dt = u64::from_str_radix(&a, 16).unwrap() >> 22;
        assert_eq!(dt, 1_766_484_900_123 - 1_420_070_400_000);
    }
}
