// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What is done to and read from an unlocked graph: the graph methods of `harness/personal/store.ts` and the graph
//! functions of `desktop/personal.ts`.
//!
//! Nothing here opens or writes a store. A caller reads the graph with [`super::Store::read`], or changes it inside
//! [`super::Store::update`]. Whether personalization is on and which store is unlocked is the caller's to check; which
//! store a graph belongs to is checked here (ADR-0014).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_policy::promotion_gate::TrustLabel;

use super::{Entity, Export, Fact, Graph, Link, Object, Text, Value, Which, now_iso};
use crate::vault_hint::VaultScope;

/// `relate` and `unrelate` with personalization off.
pub const OFF: &str = "Personalization is off.";
/// `relate` and `unrelate` on a compartment whose store is locked.
pub const COMPARTMENT_LOCKED: &str = "That compartment is locked.";
/// A report with personalization off.
pub const REPORT_OFF: &str = "Personalization is off - enable it in Settings first.";

/// The compartment of a fact (`PersonalScope`). The combined view is a [`VaultScope`] and never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set (ADR-0012)")]
pub enum Scope {
    /// Work.
    Work,
    /// Personal.
    Personal,
    /// Controlled Unclassified Information, in its own store.
    Cui,
}

impl Scope {
    /// Its name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Personal => "personal",
            Self::Cui => "cui",
        }
    }

    /// The scope of its name, when it is one.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "work" => Self::Work,
            "personal" => Self::Personal,
            "cui" => Self::Cui,
            _ => return None,
        })
    }

    /// The store its facts live in.
    pub const fn store(self) -> Which {
        match self {
            Self::Cui => Which::Cui,
            Self::Work | Self::Personal => Which::Main,
        }
    }
}

/// The kinds of a node (`UserKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set")]
pub enum UserKind {
    /// `user:preference`
    Preference,
    /// `user:decision`
    Decision,
    /// `user:goal`
    Goal,
    /// `user:interest`
    Interest,
    /// `user:skill`
    Skill,
    /// `user:behavior`
    Behavior,
    /// `user:personality`
    Personality,
    /// `user:relationship`
    Relationship,
    /// `user:link`
    Link,
}

impl UserKind {
    /// Every kind, in the order of `AGENT_KG_KINDS`.
    pub const ALL: [Self; 9] = [
        Self::Preference,
        Self::Decision,
        Self::Goal,
        Self::Interest,
        Self::Skill,
        Self::Behavior,
        Self::Personality,
        Self::Relationship,
        Self::Link,
    ];

    /// Its name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preference => "user:preference",
            Self::Decision => "user:decision",
            Self::Goal => "user:goal",
            Self::Interest => "user:interest",
            Self::Skill => "user:skill",
            Self::Behavior => "user:behavior",
            Self::Personality => "user:personality",
            Self::Relationship => "user:relationship",
            Self::Link => "user:link",
        }
    }

    /// The kind of exactly this name.
    pub fn parse(name: &Text) -> Option<Self> {
        Self::ALL.into_iter().find(|k| name == k.as_str())
    }
}

/// A fact that belongs to the other store. It holds the store of the graph that refused it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "there is nothing else to say")]
pub struct Isolation(pub Which);

impl fmt::Display for Isolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Which::Cui => "the CUI store holds only cui-scoped facts",
            Which::Main => "cui-scoped facts must go in the isolated CUI store",
        })
    }
}

impl std::error::Error for Isolation {}

/// Refuses a scope whose facts do not belong in `graph`. Call it before anything is added for such a fact.
///
/// # Errors
/// [`Isolation`].
pub fn check_scope(graph: &Graph, scope: Scope) -> Result<(), Isolation> {
    if graph.which() == scope.store() {
        Ok(())
    } else {
        Err(Isolation(graph.which()))
    }
}

/// The store that backs a view: CUI has its own, everything else is the main one.
pub fn store_of(view: VaultScope) -> Which {
    match view {
        VaultScope::Cui => Which::Cui,
        VaultScope::Work | VaultScope::Personal | VaultScope::Combined => Which::Main,
    }
}

/// The compartment something new joins while `view` is selected: the combined view is not one, so personal.
pub fn write_scope(view: VaultScope) -> Scope {
    match view {
        VaultScope::Work => Scope::Work,
        VaultScope::Personal | VaultScope::Combined => Scope::Personal,
        VaultScope::Cui => Scope::Cui,
    }
}

/// The active facts a view shows. The combined view never holds CUI, and facts of before the isolation that still
/// sit in the main store show in no view of it.
pub fn visible_facts(graph: &Graph, view: VaultScope) -> impl Iterator<Item = &Fact> {
    graph.facts.iter().filter(move |f| {
        let scope = f.scope();
        f.status() == "active"
            && match view {
                VaultScope::Work => scope == "work",
                VaultScope::Personal => scope == "personal",
                VaultScope::Cui => scope == "cui",
                VaultScope::Combined => scope != "cui",
            }
    })
}

// -- JavaScript strings ----------------------------------------------------------------------------------------------

fn is_space(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(crate::is_js_space)
}

/// `s.trim()`.
pub(super) fn trim(text: &Text) -> Text {
    let units: Vec<u16> = text.utf16().collect();
    let start = units.iter().position(|&u| !is_space(u));
    let end = units.iter().rposition(|&u| !is_space(u));
    match (start, end) {
        (Some(start), Some(end)) => Text::from_utf16(units[start..=end].iter().copied()),
        _ => Text::default(),
    }
}

/// `s.replace(/\s+/g, " ").trim()`.
pub(super) fn squash(text: &Text) -> Text {
    let units: Vec<u16> = text.utf16().collect();
    let words: Vec<&[u16]> = units
        .split(|&u| is_space(u))
        .filter(|w| !w.is_empty())
        .collect();
    Text::from_utf16(words.join(&0x20))
}

/// `s.slice(0, n)`.
pub(super) fn head(text: &Text, n: usize) -> Text {
    text.slice_utf16(0, n)
}

/// `s.toLowerCase()`.
pub(super) fn lower(text: &Text) -> Text {
    if let Some(s) = text.as_str() {
        return s.to_lowercase().into();
    }
    // Half a surrogate pair stays; the text between two of them is lowered as it is.
    let mut out = Vec::new();
    let mut run = String::new();
    for c in char::decode_utf16(text.utf16()) {
        match c {
            Ok(c) => run.push(c),
            Err(half) => {
                out.extend(run.to_lowercase().encode_utf16());
                out.push(half.unpaired_surrogate());
                run.clear();
            }
        }
    }
    out.extend(run.to_lowercase().encode_utf16());
    Text::from_utf16(out)
}

// -- ids and entries -------------------------------------------------------------------------------------------------

/// `Snowflake.next()` of `pi-utils`: 16 lowercase hex digits, the milliseconds since 2015 above a 22-bit sequence
/// that starts at random.
pub fn snowflake() -> String {
    const EPOCH_MS: u64 = 1_420_070_400_000;
    const SEQUENCE: u32 = 0x3F_FFFF;
    static LAST: LazyLock<AtomicU32> =
        LazyLock::new(|| AtomicU32::new(getrandom::u32().unwrap_or_default()));
    let sequence = LAST.fetch_add(1, Ordering::Relaxed).wrapping_add(1) & SEQUENCE;
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let ms = u64::try_from(since.as_millis()).unwrap_or(u64::MAX);
    let delta = ms.saturating_sub(EPOCH_MS).min((1 << 42) - 1);
    format!("{:016x}", (delta << 22) | u64::from(sequence))
}

/// The id of the node of this name and kind, which is added when there is none (`upsertEntity`).
pub fn upsert_entity(
    graph: &mut Graph,
    name: &Text,
    kind: UserKind,
    trust: TrustLabel,
    confidence: f64,
) -> Text {
    if let Some(found) = graph
        .entities
        .iter()
        .find(|e| e.name() == name && e.kind() == kind.as_str())
    {
        return found.id().clone();
    }
    let id = Text::from(snowflake());
    graph.entities.push(Entity(
        Object::new()
            .with("id", id.clone())
            .with("name", name.clone())
            .with("kind", kind.as_str())
            .with("trust_label", trust.as_str())
            .with("confidence", confidence)
            .with("created_at", now_iso()),
    ));
    id
}

/// What a new fact says.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the input of `addFact`")]
pub struct NewFact<'a> {
    /// The node it is about.
    pub entity_id: &'a Text,
    /// The sentence.
    pub statement: &'a Text,
    /// The label of its source.
    pub trust: TrustLabel,
    /// Its compartment.
    pub scope: Scope,
    /// 1 when not given.
    pub confidence: Option<f64>,
    /// The session it came from.
    pub session_id: Option<&'a str>,
    /// The run it came from.
    pub run_id: Option<&'a str>,
}

/// Adds an active fact and gives its id (`addFact`).
///
/// # Errors
/// [`Isolation`]; nothing was added.
pub fn add_fact(graph: &mut Graph, new: NewFact<'_>) -> Result<Text, Isolation> {
    check_scope(graph, new.scope)?;
    let id = Text::from(snowflake());
    let mut fact = Object::new()
        .with("id", id.clone())
        .with("entity_id", new.entity_id.clone())
        .with("statement", new.statement.clone())
        .with("scope", new.scope.as_str())
        .with("trust_label", new.trust.as_str())
        .with("confidence", new.confidence.unwrap_or(1.0));
    if let Some(session) = new.session_id {
        fact.set("source_session_id", session);
    }
    if let Some(run) = new.run_id {
        fact.set("source_run_id", run);
    }
    fact.set("status", "active");
    fact.set("promoted_at", now_iso());
    graph.facts.push(Fact(fact));
    Ok(id)
}

/// One fact a groom job found in documents (`groomWrite`): untrusted, with the run and where it was found.
///
/// # Errors
/// [`Isolation`]; no fact was added.
pub fn add_groomed(
    graph: &mut Graph,
    entity: &Text,
    kind: UserKind,
    statement: &Text,
    scope: Scope,
    run_id: &str,
    provenance: &Text,
) -> Result<(), Isolation> {
    check_scope(graph, scope)?;
    let entity = upsert_entity(graph, entity, kind, TrustLabel::Untrusted, 1.0);
    add_fact(
        graph,
        NewFact {
            entity_id: &entity,
            statement,
            trust: TrustLabel::Untrusted,
            scope,
            confidence: None,
            session_id: None,
            run_id: Some(run_id),
        },
    )?;
    if let Some(fact) = graph.facts.last_mut() {
        fact.0.set("provenance_artifact_id", provenance.clone());
    }
    Ok(())
}

/// Adds an edge and gives its id (`addLink`).
pub fn add_link(graph: &mut Graph, from: &Text, to: &Text, relation: &Text) -> Text {
    let id = Text::from(snowflake());
    graph.links.push(Link(
        Object::new()
            .with("id", id.clone())
            .with("from_entity_id", from.clone())
            .with("to_entity_id", to.clone())
            .with("relation", relation.clone())
            .with("created_at", now_iso()),
    ));
    id
}

/// Marks a fact forgotten; it stays in the store and is never shown again (`forgetFact`). `false` when this graph
/// has no such fact: the caller then asks the other unlocked store.
pub fn forget_fact(graph: &mut Graph, id: &Text) -> bool {
    let fact = graph.facts.iter_mut().find(|f| f.id() == id);
    let found = fact.is_some();
    if let Some(fact) = fact {
        fact.0.set("status", "forgotten");
    }
    found
}

// -- the view and its edits ------------------------------------------------------------------------------------------

/// The active facts of a view by the node they are about.
fn fact_counts(graph: &Graph, view: VaultScope) -> HashMap<&Text, usize> {
    let mut counts = HashMap::new();
    for fact in visible_facts(graph, view) {
        *counts.entry(fact.entity_id()).or_insert(0) += 1;
    }
    counts
}

/// The members of `from` under new names, those that are there.
fn pick(from: &Object, members: &[(&str, &str)]) -> Object {
    members.iter().fold(Object::new(), |mut out, &(to, name)| {
        if let Some(value) = from.get(name) {
            out.set(to, value.clone());
        }
        out
    })
}

/// `{nodes, edges, facts}` of `personalGraph`. `graph` is that of [`store_of`] the view; `None`, its store being
/// locked, gives three empty lists.
pub fn graph_view(graph: Option<&Graph>, view: VaultScope) -> Object {
    let (mut nodes, mut edges, mut facts) = (Vec::new(), Vec::new(), Vec::new());
    if let Some(graph) = graph.filter(|g| g.which() == store_of(view)) {
        let counts = fact_counts(graph, view);
        let mut ids = HashSet::new();
        for entity in &graph.entities {
            let Some(&count) = counts.get(entity.id()) else {
                continue;
            };
            ids.insert(entity.id());
            let mut node = pick(
                &entity.0,
                &[
                    ("id", "id"),
                    ("name", "name"),
                    ("kind", "kind"),
                    ("trust", "trust_label"),
                ],
            );
            node.set("count", f64::from(u32::try_from(count).unwrap_or(u32::MAX)));
            nodes.push(Value::Object(node));
        }
        for link in &graph.links {
            if ids.contains(link.from_entity_id()) && ids.contains(link.to_entity_id()) {
                edges.push(Value::Object(pick(
                    &link.0,
                    &[
                        ("from", "from_entity_id"),
                        ("to", "to_entity_id"),
                        ("relation", "relation"),
                    ],
                )));
            }
        }
        for fact in visible_facts(graph, view) {
            facts.push(Value::Object(pick(
                &fact.0,
                &[
                    ("id", "id"),
                    ("entity_id", "entity_id"),
                    ("statement", "statement"),
                    ("scope", "scope"),
                    ("trust", "trust_label"),
                    ("confidence", "confidence"),
                    ("session", "source_session_id"),
                    ("at", "promoted_at"),
                ],
            )));
        }
    }
    let mut out = Object::new();
    out.set("nodes", Value::Array(nodes));
    out.set("edges", Value::Array(edges));
    out.set("facts", Value::Array(facts));
    out
}

/// A typed relation label: no control characters, single spaces, at most 40 units, `related` when nothing is left.
fn sanitize_relation(relation: Option<&Text>) -> Text {
    let units = relation.into_iter().flat_map(Text::utf16).map(|u| {
        if matches!(u, 0..=0x1F | 0x7F..=0x9F) {
            0x20
        } else {
            u
        }
    });
    let cleaned = head(&squash(&Text::from_utf16(units)), 40);
    if cleaned.is_empty() {
        "related".into()
    } else {
        cleaned
    }
}

/// Relates two nodes of the view, as the user drew it (P-KG-REL.1), and gives the id of the edge, that of the same
/// edge when it is there already. `graph` is that of [`store_of`] the view.
///
/// # Errors
/// What to tell the user; the graph is as it was.
pub fn relate(
    graph: &mut Graph,
    view: VaultScope,
    from: &Text,
    to: &Text,
    relation: Option<&Text>,
) -> Result<Text, &'static str> {
    if graph.which() != store_of(view) {
        return Err(COMPARTMENT_LOCKED);
    }
    if from.is_empty() || to.is_empty() || from == to {
        return Err("Pick two different nodes.");
    }
    let counts = fact_counts(graph, view);
    let visible =
        |id: &Text| counts.contains_key(id) && graph.entities.iter().any(|e| e.id() == id);
    if !visible(from) || !visible(to) {
        return Err("Both nodes must be in the current view.");
    }
    let relation = sanitize_relation(relation);
    let existing = graph.links.iter().find(|l| {
        l.from_entity_id() == from && l.to_entity_id() == to && *l.relation() == relation
    });
    if let Some(link) = existing {
        return Ok(link.id().clone());
    }
    Ok(add_link(graph, from, to, &relation))
}

/// Removes the edges from `from` to `to`, only those of `relation` when one is given, and says how many (P-KG-REL.3).
///
/// # Errors
/// What to tell the user.
pub fn unrelate(
    graph: &mut Graph,
    from: &Text,
    to: &Text,
    relation: Option<&Text>,
) -> Result<usize, &'static str> {
    if from.is_empty() || to.is_empty() {
        return Err("Pick two nodes.");
    }
    let before = graph.links.len();
    graph.links.retain(|l| {
        !(l.from_entity_id() == from
            && l.to_entity_id() == to
            && relation.is_none_or(|r| l.relation() == r))
    });
    Ok(before - graph.links.len())
}

// -- the export trail ------------------------------------------------------------------------------------------------

/// Appends an audited export to the trail and gives its id (`recordExport`). `event` holds the other members in the
/// order TypeScript writes them; metadata only, never stored text.
pub fn record_export(graph: &mut Graph, mut event: Object) -> Text {
    let id = Text::from(snowflake());
    event.set("id", id.clone());
    event.set("at", now_iso());
    graph.exports.push(Export(event));
    id
}

/// The export trail of the unlocked stores, the latest first (`exportHistory`).
pub fn export_log<'a>(main: &'a Graph, cui: Option<&'a Graph>) -> Vec<&'a Export> {
    let mut log: Vec<&Export> = main
        .exports
        .iter()
        .rev()
        .chain(cui.into_iter().flat_map(|g| g.exports.iter().rev()))
        .collect();
    // The stamps are `toISOString`, whose order as text is the order `localeCompare` gives.
    log.sort_by(|a, b| b.at().utf16().cmp(a.at().utf16()));
    log
}

// -- a report --------------------------------------------------------------------------------------------------------

/// A report for a compartment whose store is locked.
pub fn report_locked(scope: Scope) -> &'static str {
    match scope {
        Scope::Cui => "The CUI knowledge graph is locked - unlock it in Settings.",
        Scope::Work | Scope::Personal => "The knowledge graph is locked - unlock it in Settings.",
    }
}

/// Puts a report into the graph as one trusted fact about one node (`addReportToKg`, ADR-0117): reports are made by
/// LUCID from the repository's own logs. `graph` is that of [`Scope::store`].
///
/// # Errors
/// What to tell the user; the graph is as it was.
pub fn add_report(
    graph: &mut Graph,
    scope: Scope,
    title: &Text,
    markdown: &Text,
) -> Result<(), String> {
    let clean = trim(markdown);
    if clean.is_empty() {
        return Err("empty report".to_owned());
    }
    check_scope(graph, scope).map_err(|e| e.to_string())?;
    let title = if title.is_empty() {
        Text::from("report")
    } else {
        trim(title)
    };
    let name = head(
        &Text::concat(&[&Text::from("Engineering Report: "), &title]),
        120,
    );
    let entity = upsert_entity(graph, &name, UserKind::Decision, TrustLabel::Trusted, 1.0);
    let statement = head(&clean, 20_000);
    add_fact(
        graph,
        NewFact {
            entity_id: &entity,
            statement: &statement,
            trust: TrustLabel::Trusted,
            scope,
            confidence: None,
            session_id: None,
            run_id: None,
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// -- counts ----------------------------------------------------------------------------------------------------------

/// Active facts by compartment (`scopeCounts`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "one count per compartment")]
pub struct Counts {
    /// Work facts.
    pub work: usize,
    /// Personal facts.
    pub personal: usize,
    /// CUI facts.
    pub cui: usize,
}

/// The counts of one graph.
pub fn scope_counts(graph: &Graph) -> Counts {
    let mut counts = Counts::default();
    for fact in graph.facts.iter().filter(|f| f.status() == "active") {
        match Scope::parse(&fact.scope().to_string_lossy()) {
            Some(Scope::Work) => counts.work += 1,
            Some(Scope::Personal) => counts.personal += 1,
            Some(Scope::Cui) => counts.cui += 1,
            None => {}
        }
    }
    counts
}

/// The number of active facts, which a lock remembers for the hint: all of the main graph, or those of
/// [`Scope::Cui`] in the CUI graph ([`scope_counts`]).
pub fn active_facts(graph: &Graph) -> usize {
    graph
        .facts
        .iter()
        .filter(|f| f.status() == "active")
        .count()
}

// -- moving CUI facts out of the main store (P9.5b) ------------------------------------------------------------------

/// The part of the main graph that moves to the CUI store.
#[derive(Debug, Clone)]
#[expect(clippy::exhaustive_structs, reason = "a subgraph")]
pub struct CuiSubgraph {
    /// The nodes the facts are about.
    pub entities: Vec<Entity>,
    /// The active CUI facts.
    pub facts: Vec<Fact>,
    /// The edges between those nodes.
    pub links: Vec<Link>,
}

impl CuiSubgraph {
    /// How many nodes the facts name.
    pub fn entity_count(&self) -> usize {
        self.facts
            .iter()
            .map(Fact::entity_id)
            .collect::<HashSet<_>>()
            .len()
    }
}

/// The CUI facts still in the main store, with their nodes and edges.
pub fn cui_subgraph(main: &Graph) -> CuiSubgraph {
    let facts: Vec<Fact> = visible_facts(main, VaultScope::Cui).cloned().collect();
    let ids: HashSet<&Text> = facts.iter().map(Fact::entity_id).collect();
    let entities = main
        .entities
        .iter()
        .filter(|e| ids.contains(e.id()))
        .cloned()
        .collect();
    let links = main
        .links
        .iter()
        .filter(|l| ids.contains(l.from_entity_id()) && ids.contains(l.to_entity_id()))
        .cloned()
        .collect();
    CuiSubgraph {
        entities,
        facts,
        links,
    }
}

/// Copies the subgraph into the CUI graph, ids and stamps unchanged; what is there already by id stays. Write the CUI
/// store before [`remove_cui`] takes the facts out of the main one.
///
/// # Errors
/// [`Isolation`] when `cui` is the main graph.
pub fn receive_cui(cui: &mut Graph, moved: &CuiSubgraph) -> Result<(), Isolation> {
    check_scope(cui, Scope::Cui)?;
    for entity in &moved.entities {
        if !cui.entities.iter().any(|e| e.id() == entity.id()) {
            cui.entities.push(entity.clone());
        }
    }
    for fact in &moved.facts {
        if !cui.facts.iter().any(|f| f.id() == fact.id()) {
            cui.facts.push(fact.clone());
        }
    }
    for link in &moved.links {
        if !cui.links.iter().any(|l| l.id() == link.id()) {
            cui.links.push(link.clone());
        }
    }
    Ok(())
}

/// Takes every CUI fact, forgotten ones too, out of the main graph.
pub fn remove_cui(main: &mut Graph) {
    if main.which() == Which::Main {
        main.facts.retain(|f| f.scope() != "cui");
    }
}
