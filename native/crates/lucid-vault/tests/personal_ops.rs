// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The cases of `harness/personal/agent_kg.test.ts`, `distiller.test.ts`, `desktop/personal_agent_kg.test.ts` and the
//! graph cases of the store tests, on this port. The scanner is the sidecar of this checkout, and stand-ins for the
//! ways a sidecar fails. Made-up data, temporary folders.

#![expect(clippy::unwrap_used, reason = "helpers of tests")]
#![expect(clippy::too_many_lines, reason = "tables of made-up cases")]

mod common;

use std::cell::Cell;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use common::{Scratch, crypto};
use lucid_base::scanner_sidecar::{Limits, Scanner};
use lucid_policy::promotion_gate::TrustLabel;
use lucid_vault::personal::agent_kg::{self, WriteContext};
use lucid_vault::personal::distiller::{self, Distilled, Extractor, Turn};
use lucid_vault::personal::ops::{self, NewFact, Scope, UserKind};
use lucid_vault::personal::{Error, Graph, Object, Store, Text, Value, Which, json, recall};
use lucid_vault::vault_hint::{VaultLockState, VaultScope};
use lucid_vault::vault_types::Secret;

const PASS: &str = "made-up passphrase one";

fn repo() -> &'static str {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap()
        .to_str()
        .unwrap()
}

fn environment() -> HashMap<String, String> {
    std::env::vars()
        .filter(|(k, _)| k != "LUCID_SCANNER_DIR" && k != "LUCID_SCANNER_BESIDE")
        .collect()
}

fn scanner() -> Scanner {
    Scanner::new(environment(), repo(), Limits::default())
}

fn value(text: &str) -> Value {
    json::parse(text.as_bytes()).unwrap()
}

fn shown(object: &Object) -> String {
    let mut out = String::new();
    object.write(&mut out);
    out
}

fn add(graph: &mut Graph, entity: &Text, statement: &str, trust: TrustLabel, scope: Scope) -> Text {
    ops::add_fact(
        graph,
        NewFact {
            entity_id: entity,
            statement: &statement.into(),
            trust,
            scope,
            confidence: None,
            session_id: None,
            run_id: None,
        },
    )
    .unwrap()
}

fn node(graph: &mut Graph, name: &str, kind: UserKind) -> Text {
    ops::upsert_entity(graph, &name.into(), kind, TrustLabel::Trusted, 1.0)
}

fn turn(text: &Text, scope: Scope) -> Turn<'_> {
    Turn {
        user_text: text,
        scope,
        session_id: None,
        run_id: None,
    }
}

fn learn(
    graph: &mut Graph,
    scanner: &Scanner,
    said: &str,
    scope: Scope,
    extractor: &Extractor<'_>,
) -> Distilled {
    distiller::distill_turn(graph, scanner, &turn(&said.into(), scope), extractor, None).unwrap()
}

fn kinds(said: &str) -> Vec<UserKind> {
    distiller::heuristic(&said.into())
        .iter()
        .map(|c| c.kind)
        .collect()
}

fn hits(graph: &Graph, query: &str) -> Vec<String> {
    agent_kg::search_graph(Some(graph), &value(query))
        .iter()
        .map(|h| h.id.to_string_lossy().into_owned())
        .collect()
}

// -- the agent -------------------------------------------------------------------------------------------------------

/// `{ id, name, kind }` and `{ id, entity, text }` with the defaults of the TypeScript tests.
fn graph(entities: &[(&str, &str, &str)], facts: &[(&str, &str, &str, &str, f64)]) -> Graph {
    let entities: Vec<String> = entities
        .iter()
        .map(|(id, name, kind)| format!(r#"{{"id":"{id}","name":"{name}","kind":"{kind}"}}"#))
        .collect();
    let facts: Vec<String> = facts
        .iter()
        .map(|(id, entity, text, trust, confidence)| {
            format!(
                r#"{{"id":"{id}","entity_id":"{entity}","statement":"{text}","scope":"personal","trust_label":"{trust}","confidence":{confidence},"status":"active"}}"#
            )
        })
        .collect();
    let document = format!(
        r#"{{"entities":[{}],"facts":[{}]}}"#,
        entities.join(","),
        facts.join(",")
    );
    Graph::decode(document.as_bytes(), Which::Main).unwrap()
}

#[test]
fn a_search_ranks_filters_and_bounds() {
    let mut found = graph(
        &[
            ("e1", "appearance", "user:preference"),
            ("e2", "editor", "user:preference"),
            ("e3", "diagrams", "user:preference"),
            ("e4", "keyboard", "user:preference"),
        ],
        &[
            (
                "fA",
                "e1",
                "prefers  DARK   Mode everywhere",
                "trusted",
                1.0,
            ),
            (
                "fB",
                "e2",
                "mode is set to dark in the editor",
                "untrusted",
                1.0,
            ),
            (
                "fC",
                "e3",
                "prefers dark colors in diagrams",
                "trusted",
                1.0,
            ),
            ("fD", "e4", "prefers vim keybindings", "trusted", 1.0),
        ],
    );
    let query = value(r#"{"query":"dark mode"}"#);
    let ranked = agent_kg::search_graph(Some(&found), &query);
    let scores: Vec<(String, f64)> = ranked
        .iter()
        .map(|h| (h.id.to_string_lossy().into_owned(), h.score))
        .collect();
    assert_eq!(
        scores,
        [("fA".into(), 3.0), ("fB".into(), 2.0), ("fC".into(), 1.25)]
    );
    assert!(agent_kg::search_graph(None, &query).is_empty(), "locked");
    for empty in [
        r#"{"query":""}"#,
        r#"{"query":"  \n\t "}"#,
        r#"{"query":7}"#,
        "{}",
        "null",
    ] {
        assert!(hits(&found, empty).is_empty(), "{empty}");
    }
    for trust in ["suspicious", "quarantined", "trustworthy", ""] {
        found.facts[0].0.set("trust_label", trust);
        assert_eq!(
            hits(&found, r#"{"query":"dark mode"}"#),
            ["fB", "fC"],
            "{trust}"
        );
    }
    found.facts[1].0.set("status", "forgotten");
    assert_eq!(hits(&found, r#"{"query":"dark mode"}"#), ["fC"]);

    // A phrase does not reach over two fields, and the kind is searchable both ways.
    let split = graph(
        &[("e1", "dark", "user:decision")],
        &[("f1", "e1", "mode", "trusted", 1.0)],
    );
    assert!((agent_kg::search_graph(Some(&split), &query)[0].score - 2.0).abs() < f64::EPSILON);
    for spelled in [r#"{"query":"decision"}"#, r#"{"query":"user:decision"}"#] {
        assert_eq!(hits(&split, spelled), ["f1"]);
    }
    for (kinds, count) in [
        (r#"["preference"]"#, 0),
        (r#"["user:decision"]"#, 1),
        (r#"["nonsense"]"#, 0),
        ("[]", 1),
    ] {
        assert_eq!(
            hits(&split, &format!(r#"{{"query":"mode","kinds":{kinds}}}"#)).len(),
            count,
            "{kinds}"
        );
    }

    // Confidence, then id.
    let tied = graph(
        &[("e1", "a", "user:preference")],
        &[
            ("f-z", "e1", "dark mode", "trusted", 0.5),
            ("f-a", "e1", "dark mode", "trusted", 0.5),
            ("f-m", "e1", "dark mode", "trusted", 0.9),
        ],
    );
    assert_eq!(
        hits(&tied, r#"{"query":"dark mode"}"#),
        ["f-m", "f-a", "f-z"]
    );

    let ids: Vec<String> = (0..30).map(|n| format!("f{n:02}")).collect();
    let many: Vec<_> = ids
        .iter()
        .map(|id| (id.as_str(), "e1", "dark mode", "trusted", 1.0))
        .collect();
    let many = graph(&[("e1", "a", "user:preference")], &many);
    for (limit, count) in [
        ("", 8),
        (r#","limit":1000"#, 25),
        (r#","limit":0"#, 1),
        (r#","limit":-5"#, 1),
        (r#","limit":3.9"#, 3),
        (r#","limit":"20""#, 8),
    ] {
        assert_eq!(
            hits(&many, &format!(r#"{{"query":"dark mode"{limit}}}"#)).len(),
            count,
            "{limit}"
        );
    }
}

const GOOD: &str =
    r#"{"kind":"user:preference","subject":"dark mode","text":"The user prefers dark mode."}"#;

fn vet(input: &str, trust: &str, scope: &str) -> Result<agent_kg::Write, String> {
    agent_kg::vet_agent_write(
        &value(input),
        WriteContext {
            trust,
            unlocked: true,
            scope,
        },
    )
}

#[test]
fn a_write_is_refused_for_lock_trust_compartment_and_shape() {
    let context = WriteContext {
        trust: "trusted",
        unlocked: false,
        scope: "personal",
    };
    let locked = agent_kg::vet_agent_write(&value(GOOD), context).unwrap_err();
    assert_eq!(locked, agent_kg::LOCKED_WRITE_REASON);
    for blocked in ["suspicious", "quarantined"] {
        let reason = vet(GOOD, blocked, "personal").unwrap_err();
        assert!(
            reason.contains(blocked) && reason.starts_with("Not stored"),
            "{reason}"
        );
    }
    for unknown in ["", "TRUSTED", "safe", "trustworthy"] {
        assert!(
            vet(GOOD, unknown, "personal")
                .unwrap_err()
                .contains("fail-closed")
        );
    }
    for admitted in ["trusted", "untrusted"] {
        assert!(vet(GOOD, admitted, "work").is_ok());
    }
    for scope in ["combined", ""] {
        assert!(
            vet(GOOD, "trusted", scope)
                .unwrap_err()
                .contains("fail-closed")
        );
    }
    assert!(
        vet(GOOD, "trusted", "cui")
            .unwrap_err()
            .contains("Knowledge panel")
    );

    for kind in UserKind::ALL {
        let input = GOOD.replace("user:preference", kind.as_str());
        assert_eq!(vet(&input, "trusted", "personal").unwrap().kind, kind);
    }
    let bare = vet(
        &GOOD.replace("user:preference", "  Preference "),
        "trusted",
        "personal",
    )
    .unwrap();
    assert_eq!(bare.kind, UserKind::Preference);
    for bad in [
        "null",
        r#""a string""#,
        "7",
        "true",
        "[]",
        "{}",
        r#"{"kind":"user:secret","subject":"x","text":"y"}"#,
        r#"{"kind":"preference","subject":"  ","text":"y"}"#,
        r#"{"kind":"preference","subject":42,"text":"y"}"#,
        r#"{"kind":"preference","subject":"x","text":{"a":1}}"#,
        r#"{"kind":"preference","subject":"x","text":"y","confidence":"high"}"#,
    ] {
        assert!(vet(bad, "trusted", "personal").is_err(), "{bad}");
    }
    let sized = |subject: usize, text: usize, entity: usize| {
        let input = format!(
            r#"{{"kind":"preference","subject":"{}","text":"{}","entity":"{}"}}"#,
            "s".repeat(subject),
            "x".repeat(text),
            "e".repeat(entity)
        );
        vet(&input, "trusted", "personal")
    };
    assert!(sized(160, 600, 160).is_ok());
    assert!(sized(161, 1, 0).is_err() && sized(1, 1, 161).is_err());
    let long = sized(1, 601, 0).unwrap_err();
    assert!(long.contains("601") && long.contains("600"), "{long}");

    // Only vetted fields come through, trimmed; confidence is clamped; a blank entity is none.
    let write = vet(
        r#"{"kind":"preference","subject":"  dark mode \n","text":" prefers it. ","confidence":5,"entity":"  ","trust_label":"trusted","id":"spoofed"}"#,
        "trusted", "personal",
    )
    .unwrap();
    assert_eq!(
        shown(&write.to_object()),
        r#"{"kind":"user:preference","subject":"dark mode","text":"prefers it.","confidence":1}"#
    );
}

const FACT: &str = r#"{"kind":"preference","subject":"dark mode","text":"Prefers dark mode in every editor and terminal."}"#;

fn retain(graph: &mut Graph, view: VaultScope, input: &str) -> String {
    shown(&agent_kg::agent_retain(Some(graph), view, &value(input)))
}

fn recalled(graph: Option<&Graph>, view: VaultScope, query: &str) -> String {
    shown(&agent_kg::agent_recall(graph, view, &value(query)))
}

#[test]
fn the_agent_writes_untrusted_facts_and_a_locked_store_says_so() {
    let mut main = Graph::new(Which::Main);
    let view = VaultScope::Personal;
    // The payload's scope is ignored: the compartment is the selected one.
    let done = retain(&mut main, view, &FACT.replace('{', r#"{"scope":"cui","#));
    assert!(done.starts_with(r#"{"ok":true,"id":""#), "{done}");
    assert_eq!(main.facts[0].scope(), "personal");
    assert_eq!(main.facts[0].trust_label(), "untrusted");
    let found = recalled(Some(&main), view, r#"{"query":"dark mode"}"#);
    assert!(
        found.contains(r#""trust":"untrusted""#) && !found.contains("locked"),
        "{found}"
    );
    let none = recalled(Some(&main), view, r#"{"query":"prefers","kinds":["goal"]}"#);
    assert_eq!(none, r#"{"ok":true,"hits":[]}"#);

    // What the session was shown makes the write stricter, never looser.
    for label in [
        r#""suspicious""#,
        r#""quarantined""#,
        r#""safe""#,
        r#""""#,
        "7",
        "null",
        r#"{"label":"trusted"}"#,
    ] {
        let refused = retain(
            &mut main,
            view,
            &FACT.replace('{', &format!(r#"{{"sourceTrust":{label},"#)),
        );
        assert!(
            refused
                .starts_with(r#"{"ok":false,"refused":"Not stored: the source of this fact is "#),
            "{refused}"
        );
    }
    let claimed = retain(
        &mut main,
        view,
        &FACT.replace('{', r#"{"sourceTrust":"trusted","#),
    );
    assert!(claimed.starts_with(r#"{"ok":true"#), "{claimed}");
    assert_eq!(main.facts[1].trust_label(), "untrusted");
    assert_eq!((main.facts.len(), main.entities.len()), (2, 1));

    // A locked store is not an empty one.
    let read = recalled(None, view, r#"{"query":"dark mode"}"#);
    assert!(
        read.starts_with(r#"{"ok":true,"locked":true,"hits":[],"reason":""#),
        "{read}"
    );
    assert!(read.contains("does not mean"), "{read}");
    let write = shown(&agent_kg::agent_retain(None, view, &value(FACT)));
    assert!(
        write.starts_with(r#"{"ok":false,"locked":true,"refused":""#) && !write.contains(r#""id""#),
        "{write}"
    );
    // The graph of the other store counts as locked too.
    assert!(
        recalled(Some(&main), VaultScope::Cui, r#"{"query":"dark"}"#).contains(r#""locked":true"#)
    );
    assert!(
        shown(&agent_kg::agent_retain(
            Some(&mut main),
            VaultScope::Cui,
            &value(FACT)
        ))
        .contains(r#""locked":true"#)
    );

    // CUI is refused on policy with its store open.
    let mut cui = Graph::new(Which::Cui);
    let refused = retain(&mut cui, VaultScope::Cui, FACT);
    assert!(
        refused.contains("Knowledge panel") && !refused.contains("locked"),
        "{refused}"
    );
    assert!(cui.facts.is_empty() && cui.entities.is_empty());
}

// -- the graph -------------------------------------------------------------------------------------------------------

#[test]
fn compartments_stay_apart_and_forgotten_stays_forgotten() {
    let (mut main, mut cui) = (Graph::new(Which::Main), Graph::new(Which::Cui));
    let m = node(&mut main, "topic", UserKind::Interest);
    assert_eq!(m, node(&mut main, "topic", UserKind::Interest));
    assert_eq!(main.entities.len(), 1);
    assert_eq!(m.len_utf16(), 16);
    let c = node(&mut cui, "program", UserKind::Behavior);
    for (which, entity, scope) in [
        (Which::Main, &m, Scope::Cui),
        (Which::Cui, &c, Scope::Personal),
        (Which::Cui, &c, Scope::Work),
    ] {
        let graph = if which == Which::Cui {
            &mut cui
        } else {
            &mut main
        };
        let refused = ops::add_fact(
            graph,
            NewFact {
                entity_id: entity,
                statement: &"x".into(),
                trust: TrustLabel::Trusted,
                scope,
                confidence: None,
                session_id: None,
                run_id: None,
            },
        );
        assert!(refused.is_err() && main.facts.is_empty() && cui.facts.is_empty());
    }
    // Learned and reported facts are held to it too, before anything is added.
    let said = Text::from("I prefer vim");
    let found = distiller::heuristic(&said);
    assert!(distiller::remember(&mut main, &found, &turn(&said, Scope::Cui)).is_err());
    assert!(ops::add_report(&mut main, Scope::Cui, &"t".into(), &"body".into()).is_err());
    assert_eq!((main.entities.len(), main.facts.len()), (1, 0));

    let own = add(
        &mut main,
        &m,
        "personal default",
        TrustLabel::Trusted,
        Scope::Personal,
    );
    add(&mut main, &m, "at work", TrustLabel::Trusted, Scope::Work);
    let counted = |g: &Graph, view| ops::visible_facts(g, view).count();
    assert_eq!(counted(&main, VaultScope::Personal), 1);
    assert_eq!(counted(&main, VaultScope::Work), 1);
    assert_eq!(counted(&main, VaultScope::Combined), 2);
    assert_eq!(
        ops::scope_counts(&main),
        ops::Counts {
            work: 1,
            personal: 1,
            cui: 0
        }
    );
    assert!(ops::forget_fact(&mut main, &own) && !ops::forget_fact(&mut main, &"nope".into()));
    assert_eq!((ops::active_facts(&main), main.facts.len()), (1, 2));

    // Moving the CUI facts of before the isolation out of the main store.
    main.facts[0].0.set("scope", "cui");
    main.facts[0].0.set("status", "active");
    let moved = ops::cui_subgraph(&main);
    assert_eq!((moved.facts.len(), moved.entity_count()), (1, 1));
    assert!(ops::receive_cui(&mut main.clone(), &moved).is_err());
    ops::receive_cui(&mut cui, &moved).unwrap();
    ops::receive_cui(&mut cui, &moved).unwrap();
    assert_eq!((cui.facts.len(), cui.facts[0].id()), (1, &own));
    ops::remove_cui(&mut main);
    assert_eq!(
        ops::scope_counts(&main),
        ops::Counts {
            work: 1,
            personal: 0,
            cui: 0
        }
    );
}

// -- the distiller ---------------------------------------------------------------------------------------------------

#[test]
fn the_offline_extractor_finds_plain_statements() {
    let found = kinds("I prefer dark mode and I like Rust. See https://example.com/page");
    for kind in [UserKind::Preference, UserKind::Interest, UserKind::Link] {
        assert!(found.contains(&kind), "{kind:?}");
    }
    let more = distiller::heuristic(
        &"I'm a security engineer and I decided to go with Postgres. I avoid Java. My goal is to ship v1. Call me Operator.".into(),
    );
    for kind in [UserKind::Decision, UserKind::Personality, UserKind::Goal] {
        assert!(more.iter().any(|c| c.kind == kind), "{kind:?}");
    }
    let said: Vec<String> = more
        .iter()
        .map(|c| c.statement.to_string_lossy().to_lowercase())
        .collect();
    assert!(
        said.iter().any(|s| s.contains("avoids java"))
            && said.iter().any(|s| s.contains("goes by operator"))
    );
    assert_eq!(kinds("Can you fix this restart() bug in my game loop?"), []);
    let chained = distiller::heuristic(&"I prefer vim and I like Rust. See https://x.com/y".into());
    assert!(chained.iter().any(|c| !c.relations.is_empty()));
    assert!(
        chained
            .iter()
            .filter(|c| c.kind == UserKind::Link)
            .all(|c| c.relations.is_empty())
    );
}

#[test]
fn a_model_proposes_and_a_cancelled_turn_learns_nothing() {
    let found = distiller::parse_model_answer(
        r#"noise [{"kind":"user:goal","entity":"P9","statement":"Ship P9.2","confidence":0.9},{"kind":"bogus","entity":"x","statement":"y"}] tail"#,
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, UserKind::Goal);

    let scanner = scanner();
    let mut main = Graph::new(Which::Main);
    let calls = Cell::new(0);
    let ask = |system: &str, _: &str| {
        assert_eq!(system, distiller::EXTRACT_SYSTEM);
        calls.set(calls.get() + 1);
        Some(
            r#"[{"kind":"user:skill","entity":"rust","statement":"Codes in Rust","relations":[{"to":"kubernetes","relation":"deploys with"}]},{"kind":"user:skill","entity":"kubernetes","statement":"Uses K8s"}]"#
                .to_owned(),
        )
    };
    let model = Extractor::Model(&ask);
    let said = Text::from("I code in Rust and deploy with Kubernetes");
    let stopped = AtomicBool::new(true);
    let result = distiller::distill_turn(
        &mut main,
        &scanner,
        &turn(&said, Scope::Work),
        &model,
        Some(&stopped),
    )
    .unwrap();
    // Cancelled is not refused: the audit keeps them apart.
    assert_eq!(
        (result.learned, result.blocked, result.reason.as_deref()),
        (0, false, Some("cancelled"))
    );
    assert_eq!((calls.get(), main.facts.len()), (0, 0));

    let result =
        distiller::distill_turn(&mut main, &scanner, &turn(&said, Scope::Work), &model, None)
            .unwrap();
    assert_eq!((result.learned, calls.get()), (2, 1));
    assert_eq!(
        ops::scope_counts(&main),
        ops::Counts {
            work: 2,
            personal: 0,
            cui: 0
        }
    );
    assert_eq!(main.links.len(), 1);
    let id = |name: &str| {
        main.entities
            .iter()
            .find(|e| e.name() == name)
            .unwrap()
            .id()
    };
    assert_eq!(
        (main.links[0].from_entity_id(), main.links[0].to_entity_id()),
        (id("rust"), id("kubernetes"))
    );
    assert_eq!(main.links[0].relation(), "deploys with");

    let failed = |_: &str, _: &str| None;
    let result = learn(
        &mut main,
        &scanner,
        "anything",
        Scope::Work,
        &Extractor::Model(&failed),
    );
    assert_eq!((result.learned, result.blocked), (0, false));
}

#[test]
fn turns_join_over_a_word_said_again() {
    let scanner = scanner();
    let mut main = Graph::new(Which::Main);
    learn(
        &mut main,
        &scanner,
        "I love premium custard",
        Scope::Personal,
        &Extractor::Heuristic,
    );
    learn(
        &mut main,
        &scanner,
        "I use Rust for systems work",
        Scope::Personal,
        &Extractor::Heuristic,
    );
    assert!(main.links.is_empty(), "no shared word");
    learn(
        &mut main,
        &scanner,
        "I love caramel on custard",
        Scope::Personal,
        &Extractor::Heuristic,
    );
    let id = |name: &str| {
        main.entities
            .iter()
            .find(|e| e.name() == name)
            .unwrap()
            .id()
    };
    let (custard, caramel) = (id("premium custard"), id("caramel on custard"));
    let joined = main.links.iter().find(|l| {
        (l.from_entity_id(), l.to_entity_id()) == (caramel, custard)
            || (l.from_entity_id(), l.to_entity_id()) == (custard, caramel)
    });
    assert_eq!(joined.unwrap().relation(), "mentioned with");
    let mut fresh = Graph::new(Which::Main);
    learn(
        &mut fresh,
        &scanner,
        "I prefer vim and I like Rust",
        Scope::Personal,
        &Extractor::Heuristic,
    );
    assert!(!fresh.links.is_empty(), "one turn's facts are chained");
}

#[test]
fn only_a_clean_scan_teaches() {
    let scanner = scanner();
    let mut main = Graph::new(Which::Main);
    let asked = Cell::new(false);
    let ask = |_: &str, _: &str| {
        asked.set(true);
        Some(r#"[{"kind":"user:goal","entity":"planted","statement":"planted"}]"#.to_owned())
    };
    // Quarantined, then suspicious.
    for (said, why) in [
        ("I like X but \u{200b} hidden", "quarantined"),
        ("I prefer tea \u{e000}", "source is suspicious"),
    ] {
        for extractor in [Extractor::Heuristic, Extractor::Model(&ask)] {
            let result = learn(&mut main, &scanner, said, Scope::Personal, &extractor);
            assert_eq!((result.learned, result.blocked), (0, true));
            assert!(result.reason.unwrap().contains(why), "{why}");
        }
    }
    assert!(!asked.get(), "a model never saw a refused text");
    assert_eq!((main.entities.len(), main.facts.len()), (0, 0));
    assert_eq!(
        learn(
            &mut main,
            &scanner,
            "ok thanks",
            Scope::Personal,
            &Extractor::Heuristic
        )
        .learned,
        0
    );
}

#[test]
fn without_a_scanner_nothing_is_learned() {
    // A sidecar that ends at once, and a Python that is not there.
    let scratch = Scratch::new("ops-dead-scanner");
    fs::write(scratch.0.join("server.py"), "import sys\nsys.exit(3)\n").unwrap();
    let mut dies = environment();
    dies.insert(
        "LUCID_SCANNER_DIR".into(),
        scratch.0.to_str().unwrap().into(),
    );
    let mut missing = environment();
    missing.insert(
        "SCANNER_PYTHON".into(),
        scratch.0.join("no-python").to_str().unwrap().into(),
    );
    for environment in [dies, missing] {
        let dead = Scanner::new(environment, repo(), Limits::default());
        let mut main = Graph::new(Which::Main);
        let result = learn(
            &mut main,
            &dead,
            "I prefer vim",
            Scope::Personal,
            &Extractor::Heuristic,
        );
        assert_eq!((result.learned, result.blocked), (0, true));
        assert!(result.reason.unwrap().starts_with("fail-closed"));
        assert_eq!(main, Graph::new(Which::Main));
    }
}

#[test]
fn a_finished_turn_is_written_to_the_store_of_the_view() {
    let scratch = Scratch::new("ops-learn");
    let store = Store::with_crypto(&scratch.0, crypto());
    let main = store.setup(Which::Main, &Secret::from(PASS)).unwrap();
    let scanner = scanner();
    let said = Text::from("I prefer vim");
    let run = |main_key, view, text: &Text| {
        distiller::learn_from_turn(
            &store,
            main_key,
            None,
            view,
            &scanner,
            text,
            &Extractor::Heuristic,
        )
    };
    let before = fs::read(store.path(Which::Main)).unwrap();
    // A locked store, and CUI selected with its store locked: nothing is written anywhere.
    assert_eq!(
        run(None, VaultScope::Personal, &said).unwrap(),
        Distilled::default()
    );
    assert_eq!(
        run(Some(&main), VaultScope::Cui, &said).unwrap(),
        Distilled::default()
    );
    assert_eq!(
        run(Some(&main), VaultScope::Personal, &"  \n ".into()).unwrap(),
        Distilled::default()
    );
    assert!(
        run(
            Some(&main),
            VaultScope::Personal,
            &"I like \u{202e}x".into()
        )
        .unwrap()
        .blocked
    );
    assert_eq!(fs::read(store.path(Which::Main)).unwrap(), before);
    assert_eq!(
        run(Some(&main), VaultScope::Combined, &said)
            .unwrap()
            .learned,
        1
    );
    let graph = store.read(Which::Main, &main).unwrap();
    assert_eq!(
        (graph.facts.len(), graph.facts[0].scope()),
        (1, &Text::from("personal"))
    );
    assert!(!store.configured(Which::Cui));

    // A fact the agent adds is there after the key is gone and the store is opened again.
    store
        .update(Which::Main, &main, |g| {
            agent_kg::agent_retain(Some(g), VaultScope::Personal, &value(FACT));
            Ok::<_, Error>(())
        })
        .unwrap();
    drop(main);
    let again = store.unlock(Which::Main, &Secret::from(PASS)).unwrap();
    assert_eq!(store.read(Which::Main, &again).unwrap().facts.len(), 2);
}

// -- recall ----------------------------------------------------------------------------------------------------------

#[test]
fn the_profile_block_holds_the_admitted_facts_of_the_view() {
    let scanner = scanner();
    let mut main = Graph::new(Which::Main);
    learn(
        &mut main,
        &scanner,
        "I prefer vim and I like Rust",
        Scope::Personal,
        &Extractor::Heuristic,
    );
    learn(
        &mut main,
        &scanner,
        "I use Kubernetes at the office",
        Scope::Work,
        &Extractor::Heuristic,
    );
    let thing = node(&mut main, "thing", UserKind::Preference);
    add(
        &mut main,
        &thing,
        "tainted fact",
        TrustLabel::Suspicious,
        Scope::Personal,
    );
    add(
        &mut main,
        &thing,
        "held fact",
        TrustLabel::Quarantined,
        Scope::Personal,
    );
    let block = |view| {
        recall::build_recall(&main, view)
            .block
            .to_string_lossy()
            .into_owned()
    };
    let personal = block(VaultScope::Personal);
    assert!(personal.starts_with("<user-profile") && personal.ends_with("\n</user-profile>"));
    assert!(
        personal.contains("- preference: Prefers vim")
            && personal.contains("- interest: Likes Rust")
    );
    for absent in ["Kubernetes", "tainted", "held"] {
        assert!(!personal.contains(absent), "{absent}");
    }
    assert!(block(VaultScope::Combined).contains("Kubernetes"));

    let mut locks = VaultLockState {
        scope: VaultScope::Personal,
        personal_configured: true,
        personal_unlocked: true,
        cui_configured: true,
        cui_unlocked: false,
        count: Some(3.0),
    };
    let said = |main, locks: &VaultLockState| {
        recall::recall_preamble(main, None, locks)
            .to_string_lossy()
            .into_owned()
    };
    assert_eq!(said(Some(&main), &locks), personal);
    locks.scope = VaultScope::Cui;
    let hint = said(Some(&main), &locks);
    assert!(!hint.is_empty() && !hint.contains("vim"), "{hint}");
    locks.scope = VaultScope::Personal;
    locks.personal_unlocked = false;
    let hint = said(None, &locks);
    assert!(!hint.is_empty() && !hint.contains("vim"), "{hint}");
    locks.personal_configured = false;
    assert_eq!(said(None, &locks), "");
}
