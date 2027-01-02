// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Learns durable facts about the user from their own words (`harness/personal/distiller.ts` and `learnFromTurn` of
//! `desktop/personal.ts`).
//!
//! The text is scanned before anything else: unless the scan says trusted, no extractor sees it and nothing is
//! learned, and no scan counts as a refusal. Only the user's text teaches, never the answer to it. A model, when one
//! is used, proposes candidates and no more; the caller gives the function that asks it.

use std::collections::HashSet;
use std::fmt;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lucid_base::scanner_sidecar::{
    GatePolicy, Scanner, TrustLabel as ScanLabel, Wait, scan_and_decide_waiting,
};
use lucid_policy::promotion_gate::TrustLabel;
use regex::Regex;

use super::ops::{self, Isolation, NewFact, Scope, UserKind, head, lower, squash, trim};
use super::{Graph, Object, Store, Text, Value, json};
use crate::vault_hint::VaultScope;
use crate::vault_types::VaultKey;

/// The system prompt of the model extractor.
pub const EXTRACT_SYSTEM: &str = "Extract DURABLE facts about the USER from their message (preferences, decisions, \
     behaviors, interests, personality, skills, goals, and links they value). Ignore ephemeral task details. Output \
     ONLY a JSON array of objects {\"kind\",\"entity\",\"statement\",\"confidence\",\"relations\"} where kind is one \
     of user:preference|decision|interest|behavior|personality|link|skill|goal|relationship. \"relations\" is an \
     OPTIONAL array of {\"to\",\"relation\"} connecting this entity to another one you also extracted, e.g. \
     {\"to\":\"kubernetes\",\"relation\":\"deploys with\"} or {\"to\":\"rust\",\"relation\":\"used for\"}. Use it to \
     show how the user's facts connect. Return [] if there is nothing durable.";

/// An edge a candidate asks for, to a node named in the same turn or made for it.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "`FactCandidate.relations`")]
pub struct Relation {
    /// The name of the other node.
    pub to: Text,
    /// The label of the edge.
    pub relation: Text,
}

/// A fact an extractor proposes (`FactCandidate`).
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "`FactCandidate`")]
pub struct Candidate {
    /// The kind of its node.
    pub kind: UserKind,
    /// The name of its node.
    pub entity: Text,
    /// The sentence.
    pub statement: Text,
    /// From 0 to 1; NaN when a model gave no number, which is stored as `null`.
    pub confidence: Option<f64>,
    /// Edges to other nodes.
    pub relations: Vec<Relation>,
}

impl Candidate {
    /// The JSON of `FactCandidate`.
    pub fn to_object(&self) -> Object {
        let mut out = Object::new()
            .with("kind", self.kind.as_str())
            .with("entity", self.entity.clone())
            .with("statement", self.statement.clone());
        if let Some(confidence) = self.confidence {
            out.set("confidence", confidence);
        }
        if !self.relations.is_empty() {
            let relations = self.relations.iter().map(|r| {
                Value::Object(
                    Object::new()
                        .with("to", r.to.clone())
                        .with("relation", r.relation.clone()),
                )
            });
            out.set("relations", Value::Array(relations.collect()));
        }
        out
    }
}

/// Who proposes the candidates of a clean text.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_enums, reason = "the two extractors")]
pub enum Extractor<'a> {
    /// The patterns of [`heuristic`]: offline and without cost.
    Heuristic,
    /// A model: `(system, user)` gives its answer, `None` when the call failed. A caller that can be cancelled ends
    /// the call from inside the function.
    Model(&'a dyn Fn(&str, &str) -> Option<String>),
}

impl fmt::Debug for Extractor<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Heuristic => "Heuristic",
            Self::Model(_) => "Model",
        })
    }
}

// -- the patterns ----------------------------------------------------------------------------------------------------

// The patterns of TypeScript have no `u` flag: they count UTF-16 units, and `\b`, `\w` and `i` are ASCII's. So they
// run on the text with one character for each unit, a surrogate moved to a private plane, and say `(?i-u:..)` and
// `(?-u:\b)`. `{S}` is JavaScript's `\s`.

const SPACE: &str =
    r"\t\n\x0B\x0C\r \xA0\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}";

fn regex(pattern: &str) -> Regex {
    Regex::new(&pattern.replace("{S}", SPACE)).expect("a pattern of this module")
}

static PATTERNS: LazyLock<[(Regex, UserKind, &str); 11]> = LazyLock::new(|| {
    use UserKind::{Behavior, Decision, Goal, Interest, Personality, Preference, Skill};
    [
        (
            r"(?-u:\b)(?i-u:i (?:prefer|favou?r))[{S}]+([^.,;!?\n]{2,60})",
            Preference,
            "Prefers",
        ),
        (
            r"(?-u:\b)(?i-u:i (?:like|love|enjoy|am into|am a fan of))[{S}]+([^.,;!?\n]{2,60})",
            Interest,
            "Likes",
        ),
        (
            r"(?-u:\b)(?i-u:i (?:dislike|hate|avoid|can'?t stand|don'?t like))[{S}]+([^.,;!?\n]{2,60})",
            Preference,
            "Avoids",
        ),
        (
            r"(?-u:\b)(?i-u:i (?:use|work with|code in|write|build with|am on|run|develop in))[{S}]+([^.,;!?\n]{2,50})",
            Skill,
            "Uses",
        ),
        (
            r"(?-u:\b)(?i-u:i (?:decided|chose|went with|picked|am going with|will go with))[{S}]+(?:(?i-u:to use)[{S}]+)?([^.,;!?\n]{2,60})",
            Decision,
            "Chose",
        ),
        (
            r"(?-u:\b)(?i-u:i (?:always|usually|tend to|generally|never))[{S}]+([^.,;!?\n]{3,70})",
            Behavior,
            "Tends to",
        ),
        (
            r"(?-u:\b)(?i-u:i(?:'m| am))[{S}]+(?i-u:working on|building|focused on|trying to)[{S}]+([^.,;!?\n]{3,70})",
            Goal,
            "Working on",
        ),
        (
            r"(?-u:\b)(?i-u:my (?:goal|aim|plan) is to)[{S}]+([^.,;!?\n]{3,70})",
            Goal,
            "Goal:",
        ),
        (
            r"(?-u:\b)(?i-u:i(?:'m| am))[{S}]+(?:(?i-u:an?)[{S}]+)?([A-Za-z][0-9A-Za-z_ /+-]{2,40}?(?i-u:engineer|developer|dev|designer|manager|analyst|scientist|architect|consultant|lead|founder|student|researcher|admin|devops|sre|pm|operator|hacker))(?-u:\b)",
            Personality,
            "Is a",
        ),
        (
            r"(?-u:\b)(?i-u:(?:remember|note|keep in mind) that)[{S}]+([^.\n]{3,120})",
            Preference,
            "Note",
        ),
        (
            r"(?-u:\b)(?i-u:call me|my name is|i'?m called)[{S}]+([A-Za-z][0-9A-Za-z_'-]{1,30})(?-u:\b)",
            Personality,
            "Goes by",
        ),
    ]
    .map(|(pattern, kind, verb)| (regex(pattern), kind, verb))
});

static URL: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?-u:\b)(?i-u:https?://)[^{S})\]<>"']{6,200}"#));

/// The first of the private plane the surrogates move to.
const MOVED: u32 = 0xF_0000;

/// One character for each UTF-16 unit.
fn by_unit(text: &Text) -> String {
    text.utf16()
        .filter_map(|unit| {
            let code = u32::from(unit);
            char::from_u32(code).or_else(|| char::from_u32(MOVED + code - 0xD800))
        })
        .collect()
}

/// The text of a part of [`by_unit`].
fn from_unit(part: &str) -> Text {
    Text::from_utf16(part.chars().filter_map(|c| {
        let code = u32::from(c);
        u16::try_from(code)
            .or_else(|_| u16::try_from(code - MOVED + 0xD800))
            .ok()
    }))
}

/// `clip` of the distiller: white space folded, then the first `n` units.
fn clip(text: &Text, n: usize) -> Text {
    head(&squash(text), n)
}

fn join(before: &str, text: &Text) -> Text {
    Text::concat(&[&Text::from(before), text])
}

/// The offline extractor (`heuristicExtractor`): plain statements about oneself, and links.
pub fn heuristic(user: &Text) -> Vec<Candidate> {
    let units = by_unit(user);
    let mut found = Vec::new();
    for (pattern, kind, verb) in PATTERNS.iter() {
        for captures in pattern.captures_iter(&units) {
            let object = clip(&from_unit(captures.get(1).map_or("", |m| m.as_str())), 60);
            if object.len_utf16() < 2 {
                continue;
            }
            found.push(Candidate {
                kind: *kind,
                entity: head(&lower(&object), 48),
                statement: join(&format!("{verb} "), &object),
                confidence: Some(0.6),
                relations: Vec::new(),
            });
        }
    }
    for url in URL.find_iter(&units) {
        let url = from_unit(url.as_str());
        found.push(Candidate {
            kind: UserKind::Link,
            entity: head(&url, 80),
            statement: join("Saved link: ", &url),
            confidence: Some(0.5),
            relations: Vec::new(),
        });
    }
    let mut seen = HashSet::new();
    found.retain(|c| seen.insert((c.kind.as_str(), lower(&c.statement))));
    found.truncate(12);
    // Facts of one turn belong together: the others are chained, links not.
    let chain: Vec<usize> = (0..found.len())
        .filter(|&i| found[i].kind != UserKind::Link)
        .collect();
    for pair in chain.windows(2) {
        let to = found[pair[1]].entity.clone();
        found[pair[0]].relations.push(Relation {
            to,
            relation: "mentioned with".into(),
        });
    }
    found
}

// -- the model -------------------------------------------------------------------------------------------------------

/// `String(value ?? "")`.
fn js_string(value: Option<&Value>) -> Text {
    match value {
        None | Some(Value::Null) => Text::default(),
        Some(Value::Bool(v)) => if *v { "true" } else { "false" }.into(),
        Some(Value::Number(n)) => crate::js::number_text(*n).into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    out.push(u16::from(b','));
                }
                out.extend(js_string(Some(item)).utf16());
            }
            Text::from_utf16(out)
        }
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// `Number(s)`.
fn string_number(text: &Text) -> f64 {
    let text = trim(text);
    let Some(s) = text.as_str() else {
        return f64::NAN;
    };
    match s {
        "" => return 0.0,
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let radix = match s.get(..2) {
        Some("0x" | "0X") => Some(16),
        Some("0o" | "0O") => Some(8),
        Some("0b" | "0B") => Some(2),
        _ => None,
    };
    if let Some(radix) = radix {
        let digits = s.get(2..).unwrap_or_default();
        if digits.is_empty() {
            return f64::NAN;
        }
        return digits
            .chars()
            .try_fold(0.0, |sum, c| {
                Some(sum * f64::from(radix) + f64::from(c.to_digit(radix)?))
            })
            .unwrap_or(f64::NAN);
    }
    // Rust also reads `inf` and `nan`, which JavaScript does not.
    if s.bytes()
        .all(|b| b.is_ascii_digit() || b".eE+-".contains(&b))
    {
        s.parse().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

/// `Math.max(0, Math.min(1, Number(value ?? 0.7)))`, NaN staying NaN.
fn confidence(value: Option<&Value>) -> f64 {
    let n = match value {
        None | Some(Value::Null) => 0.7,
        Some(Value::Bool(v)) => f64::from(u8::from(*v)),
        Some(Value::Number(n)) => *n,
        Some(Value::String(s)) => string_number(s),
        Some(array @ Value::Array(_)) => string_number(&js_string(Some(array))),
        Some(Value::Object(_)) => f64::NAN,
    };
    if n.is_nan() { n } else { n.clamp(0.0, 1.0) }
}

/// What a model's answer proposes: the JSON array in it, of which nothing is believed but its shape.
pub fn parse_model_answer(answer: &str) -> Vec<Candidate> {
    let (Some(start), Some(end)) = (answer.find('['), answer.rfind(']')) else {
        return Vec::new();
    };
    let Some(Value::Array(items)) = answer
        .get(start..=end)
        .and_then(|json| json::parse(json.as_bytes()))
    else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for item in items {
        let Value::Object(item) = item else {
            continue;
        };
        let Some(kind) = UserKind::parse(&js_string(item.get("kind"))) else {
            continue;
        };
        let entity = clip(&js_string(item.get("entity")), 60);
        let statement = clip(&js_string(item.get("statement")), 140);
        if entity.len_utf16() < 2 || statement.len_utf16() < 3 {
            continue;
        }
        let mut relations = Vec::new();
        if let Some(Value::Array(asked)) = item.get("relations") {
            for asked in asked {
                let Value::Object(asked) = asked else {
                    continue;
                };
                let to = head(&lower(&clip(&js_string(asked.get("to")), 60)), 48);
                if to.len_utf16() < 2 {
                    continue;
                }
                let label = match asked.get("relation") {
                    None | Some(Value::Null) => "related".into(),
                    given => clip(&js_string(given), 40),
                };
                let relation = if label.is_empty() {
                    "related".into()
                } else {
                    label
                };
                relations.push(Relation { to, relation });
            }
        }
        found.push(Candidate {
            kind,
            entity: head(&lower(&entity), 48),
            statement,
            confidence: Some(confidence(item.get("confidence"))),
            relations,
        });
        if found.len() == 16 {
            break;
        }
    }
    found
}

// -- the gated pipeline ----------------------------------------------------------------------------------------------

/// What came of a turn.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "`DistillResult`")]
pub struct Distilled {
    /// Facts added.
    pub learned: usize,
    /// The scan refused the text.
    pub blocked: bool,
    /// Why nothing was looked at.
    pub reason: Option<String>,
    /// Blocked only because the scanner gave no answer.
    pub no_answer: bool,
}

/// The turn a fact is learned from.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the options of `distillTurn`")]
pub struct Turn<'a> {
    /// What the user wrote.
    pub user_text: &'a Text,
    /// Where the facts go.
    pub scope: Scope,
    /// The session of the text.
    pub session_id: Option<&'a str>,
    /// The run of the text.
    pub run_id: Option<&'a str>,
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

/// Scans the text and, when it is clean, gives what the extractor proposes. It touches no graph, so no lock need be
/// held while the scanner and a model are asked. Blocks the calling thread.
///
/// # Errors
/// The result of a turn that taught nothing: cancelled, or refused by the scan.
pub fn candidates(
    scanner: &Scanner,
    user_text: &Text,
    extractor: &Extractor<'_>,
    cancel: Option<&AtomicBool>,
    wait: Option<Duration>,
) -> Result<Vec<Candidate>, Distilled> {
    let stopped = || Distilled {
        learned: 0,
        blocked: false,
        reason: Some("cancelled".to_owned()),
        no_answer: false,
    };
    if cancelled(cancel) {
        return Err(stopped());
    }
    // Half a surrogate pair is scanned as U+FFFD: the scanner has no finding for either.
    let text = user_text.to_string_lossy();
    // With `wait`, the scan gets that long instead of the client's limit.
    let wait = wait.map(|timeout| Wait { timeout, cancel });
    let decision = scan_and_decide_waiting(scanner, &text, &GatePolicy::default(), wait.as_ref());
    if decision.block() || decision.trust_label() != ScanLabel::Trusted {
        let reason = if decision.block() {
            decision.reason().to_owned()
        } else {
            format!("source is {}", decision.trust_label().as_str())
        };
        return Err(Distilled {
            learned: 0,
            blocked: true,
            reason: Some(reason),
            no_answer: decision.no_answer(),
        });
    }
    Ok(match extractor {
        Extractor::Heuristic => heuristic(user_text),
        Extractor::Model(_) if cancelled(cancel) => Vec::new(),
        Extractor::Model(ask) => ask(EXTRACT_SYSTEM, &text)
            .map(|answer| parse_model_answer(&answer))
            .unwrap_or_default(),
    })
}

/// Words that link no two turns.
const STOP: &str = " this that with from your have they them what when about into over also just very much such then \
     than each some like really want need make made does done using used would could should more ";
/// The most edges to earlier nodes one turn adds.
const CROSS_LINKS: usize = 3;

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        .filter(|w| !w.is_empty())
}

/// The key of an edge whichever way it runs.
fn pair(a: &Text, b: &Text) -> (Text, Text) {
    if a.utf16().lt(b.utf16()) {
        (a.clone(), b.clone())
    } else {
        (b.clone(), a.clone())
    }
}

/// Adds the candidates of [`candidates`] to the graph as trusted facts, with their edges and those to earlier nodes
/// the text names again, and says how many facts were added.
///
/// # Errors
/// [`Isolation`]; nothing was added.
pub fn remember(
    graph: &mut Graph,
    found: &[Candidate],
    turn: &Turn<'_>,
) -> Result<usize, Isolation> {
    if found.is_empty() {
        return Ok(0);
    }
    ops::check_scope(graph, turn.scope)?;
    let (entities, links) = (graph.entities.len(), graph.links.len());
    // Every node first, so that an edge finds the node of its own kind. By lower-case name, in order.
    let mut by_name: Vec<(Text, Text)> = Vec::new();
    let put = |by_name: &mut Vec<(Text, Text)>, name: Text, id: Text| match by_name
        .iter_mut()
        .find(|(n, _)| *n == name)
    {
        Some((_, old)) => *old = id,
        None => by_name.push((name, id)),
    };
    let named = |by_name: &[(Text, Text)], name: &Text| {
        by_name
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, id)| id.clone())
    };
    for c in found {
        let id = ops::upsert_entity(
            graph,
            &c.entity,
            c.kind,
            TrustLabel::Trusted,
            c.confidence.unwrap_or(1.0),
        );
        put(&mut by_name, lower(&c.entity), id);
    }

    let mut drawn = HashSet::new();
    for c in found {
        let own = lower(&c.entity);
        let Some(from) = named(&by_name, &own) else {
            continue;
        };
        ops::add_fact(
            graph,
            NewFact {
                entity_id: &from,
                statement: &c.statement,
                trust: TrustLabel::Trusted,
                scope: turn.scope,
                confidence: c.confidence,
                session_id: turn.session_id,
                run_id: turn.run_id,
            },
        )?;
        for asked in &c.relations {
            let to_name = head(&lower(&clip(&asked.to, 60)), 48);
            if to_name.len_utf16() < 2 || to_name == own {
                continue;
            }
            let to = named(&by_name, &to_name).unwrap_or_else(|| {
                let id = ops::upsert_entity(graph, &to_name, c.kind, TrustLabel::Trusted, 1.0);
                put(&mut by_name, to_name.clone(), id.clone());
                id
            });
            let (a, b) = pair(&from, &to);
            if drawn.insert((a, b, asked.relation.clone())) {
                ops::add_link(graph, &from, &to, &asked.relation);
            }
        }
    }

    // The first node this turn made is joined to earlier ones whose name the text says again.
    let earlier = &graph.entities[..entities];
    let subject = by_name
        .iter()
        .map(|(_, id)| id)
        .find(|id| !earlier.iter().any(|e| e.id() == *id));
    if let Some(subject) = subject {
        let said = lower(turn.user_text);
        let said: HashSet<String> = words(&said.to_string_lossy()).map(str::to_owned).collect();
        let mut joined: HashSet<(Text, Text)> = graph.links[..links]
            .iter()
            .map(|l| pair(l.from_entity_id(), l.to_entity_id()))
            .collect();
        let again: Vec<Text> = earlier
            .iter()
            .filter(|e| e.id() != subject)
            .filter(|e| {
                words(&lower(e.name()).to_string_lossy())
                    .any(|w| w.len() >= 4 && !STOP.contains(&format!(" {w} ")) && said.contains(w))
            })
            .map(|e| e.id().clone())
            .filter(|id| joined.insert(pair(subject, id)))
            .take(CROSS_LINKS)
            .collect();
        for id in again {
            ops::add_link(graph, subject, &id, &"mentioned with".into());
        }
    }
    Ok(found.len())
}

/// One turn on a graph in memory (`distillTurn`): [`candidates`], then [`remember`]. The caller writes the graph when
/// something was learned.
///
/// # Errors
/// [`Isolation`] when the graph is not that of the scope.
pub fn distill_turn(
    graph: &mut Graph,
    scanner: &Scanner,
    turn: &Turn<'_>,
    extractor: &Extractor<'_>,
    cancel: Option<&AtomicBool>,
) -> Result<Distilled, Isolation> {
    match candidates(scanner, turn.user_text, extractor, cancel, None) {
        Err(nothing) => Ok(nothing),
        Ok(found) => Ok(Distilled {
            learned: remember(graph, &found, turn)?,
            blocked: false,
            reason: None,
            no_answer: false,
        }),
    }
}

/// Learns from one finished turn (`learnFromTurn`). With personalization off the caller does not ask. The facts join
/// the selected view's compartment (personal for the combined view). When the store of that compartment is locked its
/// key is `None`, and nothing is scanned or learned: a CUI fact never goes to the main store.
///
/// # Errors
/// The store could not be read or written; nothing was learned.
pub fn learn_from_turn(
    store: &Store,
    main: Option<&VaultKey>,
    cui: Option<&VaultKey>,
    view: VaultScope,
    scanner: &Scanner,
    user_text: &Text,
    extractor: &Extractor<'_>,
) -> Result<Distilled, super::Error> {
    let scope = ops::write_scope(view);
    let key = match scope {
        Scope::Cui => cui,
        Scope::Work | Scope::Personal => main,
    };
    let Some(key) = key.filter(|_| !trim(user_text).is_empty()) else {
        return Ok(Distilled::default());
    };
    let found = match candidates(scanner, user_text, extractor, None, None) {
        Err(nothing) => return Ok(nothing),
        Ok(found) if found.is_empty() => return Ok(Distilled::default()),
        Ok(found) => found,
    };
    let turn = Turn {
        user_text,
        scope,
        session_id: None,
        run_id: None,
    };
    // `remember` refuses only a graph of the other store, and this one is the scope's.
    let learned = store.update(scope.store(), key, |graph| {
        Ok::<_, super::Error>(remember(graph, &found, &turn).unwrap_or_default())
    })?;
    Ok(Distilled {
        learned,
        blocked: false,
        reason: None,
        no_answer: false,
    })
}
