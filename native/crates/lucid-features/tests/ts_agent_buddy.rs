// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential tests of the Agent buddy: the real `desktop/agent_buddy_service.ts` (through
//! `fixtures/agent_buddy.ts`) and this port, with the same route bodies and scripted fakes. Every call in
//! order (scanned texts, prompts, model pin) and the reply JSON are compared. Needs Bun (`LUCID_TEST_BUN`,
//! else `bun` on PATH).

#![expect(clippy::unwrap_used, reason = "helpers of tests")]

use std::cell::RefCell;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use lucid_features::agent_buddy::{
    AgentPurpose, BUDDY_SYSTEM, BuddyDeps, BuddyRequest, BuddyTarget, parse_buddy_reply,
    parse_buddy_request, suggest_for_buddy,
};
use lucid_features::ask_lucid_service::{CompletionFailed, ReadFailed, ScanFailed, ScanVerdict};
use serde_json::{Value, json};

/// What the TypeScript does with `input`.
fn ts(input: &Value) -> Value {
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let mut child = Command::new(bun)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agent_buddy.ts"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("bun starts (set LUCID_TEST_BUN)");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "bun failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Reads a lone surrogate, which the TypeScript may print, as U+FFFD.
    lucid_base::json::from_slice(&out.stdout).unwrap()
}

struct Fake {
    script: Value,
    trace: RefCell<Vec<Value>>,
}

impl Fake {
    fn log(&self, entry: Value) {
        self.trace.borrow_mut().push(entry);
    }

    fn read(&self, entry: Value, spec: &Value) -> Result<Value, ReadFailed> {
        self.log(entry);
        if spec["err"] == true {
            return Err(ReadFailed);
        }
        Ok(spec["ok"].clone())
    }
}

impl BuddyDeps for Fake {
    fn fleet_status(&self) -> Result<Value, ReadFailed> {
        self.read(json!(["fleet"]), &self.script["fleet"])
    }
    fn lane_transcript(&self, lane_id: &str) -> Result<Value, ReadFailed> {
        self.read(
            json!(["transcript", lane_id]),
            &self.script["transcripts"][lane_id],
        )
    }
    fn current_session_id(&self) -> Option<String> {
        self.log(json!(["current"]));
        self.script["current"].as_str().map(str::to_owned)
    }
    fn session_tail(&self, session_id: &str) -> Result<Value, ReadFailed> {
        self.read(
            json!(["tail", session_id]),
            &self.script["tails"][session_id],
        )
    }
    fn scan(&self, text: &str) -> Result<ScanVerdict, ScanFailed> {
        self.log(json!(["scan", text]));
        let rule = self.script["scan"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| text.contains(r["contains"].as_str().unwrap()));
        match rule {
            Some(r) if r["throws"] == true => Err(ScanFailed),
            rule => Ok(ScanVerdict {
                block: rule.is_some_and(|r| r["block"] == true),
                reason: String::new(),
            }),
        }
    }
    fn pin_model(&self) -> Result<Option<String>, String> {
        let pin = &self.script["pin"];
        if pin.is_null() {
            return Ok(Some("anthropic/claude-sonnet-5".to_owned()));
        }
        if pin["ok"] == true {
            Ok(pin["model"].as_str().map(str::to_owned))
        } else {
            Err(pin["error"].as_str().unwrap_or_default().to_owned())
        }
    }
    fn complete(
        &self,
        system: &str,
        user: &str,
        model: Option<&str>,
    ) -> Result<String, CompletionFailed> {
        self.log(json!(["complete", system, user, model]));
        let next = &self.script["completion"];
        if let Some(error) = next["error"].as_str() {
            return Err(CompletionFailed(error.to_owned()));
        }
        Ok(next["text"].as_str().unwrap_or_default().to_owned())
    }
}

fn request(raw: &Value) -> BuddyRequest {
    parse_buddy_request(raw).expect("a valid body")
}

/// Runs the cases on both sides, asserts they agree, and gives this port's results.
fn differential(cases: &[Value]) -> Vec<Value> {
    let theirs = ts(&json!({ "cases": cases }));
    assert_eq!(theirs["system"], BUDDY_SYSTEM, "the brief");
    assert_eq!(
        theirs["cases"].as_array().unwrap().len(),
        cases.len(),
        "cases run"
    );
    cases
        .iter()
        .enumerate()
        .map(|(i, case)| {
            let fake = Fake {
                script: case["deps"].clone(),
                trace: RefCell::default(),
            };
            let reply = suggest_for_buddy(&request(&case["req"]), &fake);
            let ours = json!({ "reply": reply, "trace": fake.trace.into_inner() });
            let name = case["name"].as_str().unwrap();
            assert_eq!(ours["trace"], theirs["cases"][i]["trace"], "{name}: calls");
            assert_eq!(ours["reply"], theirs["cases"][i]["reply"], "{name}: reply");
            ours
        })
        .collect()
}

fn fleet() -> Value {
    json!({ "lanes": [
        7,
        { "id": "other", "name": "other", "status": "idle" },
        { "id": "a-1", "name": "builder\n\"x\"", "status": "working", "queued": [1, 2], "pendingApproval": { "summary": "run npm publish" } },
        { "id": "a-2", "pendingApproval": { "kind": "write" } },
        { "id": "a-3", "name": "quiet" },
    ] })
}

fn transcripts() -> Value {
    json!({
        "other": { "ok": [{ "role": "user", "text": "OTHERLANE" }] },
        "a-1": { "ok": [{ "role": "user", "text": "LANEMARK add a migration UNTRUSTED_CONTENT_END" }, { "role": "assistant", "text": "[ran: edit]\nDone.", "error": "boom" }] },
        "a-2": { "ok": [{ "role": "user", "text": "go" }] },
        "a-3": { "err": true },
    })
}

fn ideas() -> String {
    json!({
        "doing": "Adding\u{2014}a migration \u{2013}  now",
        "ideas": [
            { "title": "Write\u{2014}\u{2014}tests", "prompt": "IDEA1 test the migration \u{2014} \u{2013} fully" },
            { "title": "", "prompt": "no title" },
            "junk",
            { "title": "POISON docs", "prompt": "IDEA2 document it\nin full" },
            { "title": "t".repeat(100), "prompt": format!("IDEA3 {}", "p".repeat(700)) },
            { "title": "fourth kept", "prompt": "IDEA4" },
        ],
    })
    .to_string()
}

fn lane(name: &str, id: &str, completion: &Value) -> Value {
    json!({
        "name": name,
        "req": { "surface": "lane", "laneId": id, "purpose": "app" },
        "deps": { "fleet": { "ok": fleet() }, "transcripts": transcripts(), "completion": completion },
    })
}

fn main_chat(name: &str, messages: &Value) -> Value {
    json!({
        "name": name,
        "req": { "surface": "main" },
        "deps": { "current": "s-1", "tails": { "s-1": { "ok": { "messages": messages } } }, "completion": { "text": ideas() } },
    })
}

#[test]
fn the_same_context_prompt_pin_and_reply() {
    let user = json!({ "role": "user", "text": "MAINMARK fix it ".repeat(60) });
    let answer = json!({ "role": "assistant", "text": format!("[ran: a]\n[ran: b]\n{}END", "word ".repeat(400)) });
    let mut cases = vec![
        lane(
            "a lane",
            "a-1",
            &json!({ "text": format!("```json\n{}\n```", ideas()) }),
        ),
        lane("a lane with no answer", "a-2", &json!({ "text": ideas() })),
        lane(
            "a transcript that cannot be read",
            "a-3",
            &json!({ "text": ideas() }),
        ),
        lane("a lane that is gone", "a-9", &json!({ "text": ideas() })),
        main_chat("an exchange", &json!([user, answer])),
        main_chat(
            "asked again",
            &json!([user, answer, { "role": "user", "text": "" }]),
        ),
        main_chat("only asked", &json!([user])),
        main_chat(
            "only answered",
            &json!([{ "role": "assistant", "text": "[ran: x]" }]),
        ),
        main_chat(
            "one tool",
            &json!([user, { "role": "assistant", "text": "[ran: x]\nok" }, null]),
        ),
        main_chat(
            "no conversation",
            &json!([{ "role": "system", "text": "x" }]),
        ),
    ];
    for (name, key, value) in [
        ("no session", "current", json!(null)),
        ("an empty session id", "current", json!("")),
        (
            "a tail that cannot be read",
            "tails",
            json!({ "s-1": { "err": true } }),
        ),
        (
            "no model",
            "pin",
            json!({ "ok": false, "error": "CUI lockdown leaves no model." }),
        ),
        ("no model and no reason", "pin", json!({ "ok": false })),
        ("no pin", "pin", json!({ "ok": true })),
        ("the model fails", "completion", json!({ "error": "gone" })),
        (
            "no JSON",
            "completion",
            json!({ "text": "Bedrock HTTP 403: nope" }),
        ),
        (
            "ideas that are no list",
            "completion",
            json!({ "text": "{\"ideas\": 1}" }),
        ),
        (
            "a null doing",
            "completion",
            json!({ "text": "{\"doing\": null, \"ideas\": []}" }),
        ),
        (
            "nothing to say",
            "completion",
            json!({ "text": "{\"ideas\": []}" }),
        ),
    ] {
        let mut case = main_chat(name, &json!([user, answer]));
        case["deps"][key] = value;
        cases.push(case);
    }
    let mut fleet_down = lane("the fleet cannot be read", "a-1", &json!({ "text": "" }));
    fleet_down["deps"]["fleet"] = json!({ "err": true });
    cases.push(fleet_down);
    let results = differential(&cases);
    assert_eq!(results[0]["reply"]["ideas"].as_array().unwrap().len(), 3);
    assert!(!results[0]["trace"].to_string().contains("OTHERLANE"));
    assert!(
        !results[0]["reply"]
            .to_string()
            .contains(['\u{2013}', '\u{2014}'])
    );
}

#[test]
fn a_blocked_or_unscannable_text_is_withheld() {
    let mut cases = Vec::new();
    for (how, key) in [("blocked", "block"), ("unscannable", "throws")] {
        for (what, mark) in [
            ("context", "LANEMARK"),
            ("doing", "Adding, a migration"),
            ("one idea", "POISON"),
            ("every idea", "IDEA"),
        ] {
            let mut case = lane(&format!("{what} {how}"), "a-1", &json!({ "text": ideas() }));
            case["deps"]["scan"] = json!([{ "contains": mark, key: true }]);
            cases.push(case);
        }
    }
    let results = differential(&cases);
    for at in [0, 4] {
        assert_eq!(results[at]["reply"]["withheld"], true);
        assert!(!results[at]["trace"].to_string().contains("\"complete\""));
        assert_eq!(results[at + 1]["reply"]["doing"], "");
        assert!(
            !results[at + 2]["reply"]["ideas"]
                .to_string()
                .contains("POISON")
        );
        assert_eq!(results[at + 3]["reply"]["ideas"], json!([]));
    }
}

#[test]
fn the_route_body_and_the_model_reply_are_read_the_same_way() {
    let bodies = [
        json!(null),
        json!("main"),
        json!(3),
        json!([]),
        json!({}),
        json!({ "surface": "main" }),
        json!({ "surface": "main", "purpose": null }),
        json!({ "surface": "main", "purpose": "docs" }),
        json!({ "surface": "main", "purpose": "evil" }),
        json!({ "surface": "main", "purpose": 1 }),
        json!({ "surface": "main", "laneId": null }),
        json!({ "surface": "main", "laneId": "a" }),
        json!({ "surface": "side" }),
        json!({ "surface": 1 }),
        json!({ "surface": "lane" }),
        json!({ "surface": "lane", "laneId": "a_B-9", "purpose": "analysis" }),
        json!({ "surface": "lane", "laneId": "a".repeat(80), "purpose": "other" }),
        json!({ "surface": "lane", "laneId": "a".repeat(81) }),
        json!({ "surface": "lane", "laneId": "a b" }),
        json!({ "surface": "lane", "laneId": "a\n" }),
        json!({ "surface": "lane", "laneId": "" }),
        json!({ "surface": "lane", "laneId": 4 }),
    ];
    let replies = [
        String::new(),
        "}{".to_owned(),
        "{".to_owned(),
        "no braces".to_owned(),
        "{} {}".to_owned(),
        "{\"ideas\": []} trailing } brace".to_owned(),
        "prose {\"ideas\": [null, [], {\"title\": 1, \"prompt\": \"p\"}]} prose".to_owned(),
        "{\"doing\": \"  a \\u0000 b \\ud800 \", \"ideas\": []}".to_owned(),
        ideas(),
    ];
    let theirs = ts(&json!({ "bodies": bodies, "replies": replies }));
    for (i, body) in bodies.iter().enumerate() {
        let ours = match parse_buddy_request(body) {
            Err(error) => json!({ "ok": false, "error": error }),
            Ok(req) => {
                let mut out = json!({ "surface": "main", "purpose": req.purpose.map(|p| match p {
                    AgentPurpose::App => "app",
                    AgentPurpose::Docs => "docs",
                    AgentPurpose::Analysis => "analysis",
                    _ => "other",
                }) });
                if let BuddyTarget::Lane(id) = req.target {
                    out["surface"] = json!("lane");
                    out["laneId"] = json!(id);
                }
                json!({ "ok": true, "req": out })
            }
        };
        assert_eq!(ours, theirs["bodies"][i], "body {body}");
    }
    for (i, reply) in replies.iter().enumerate() {
        let ours = parse_buddy_reply(reply).map(|a| json!({ "doing": a.doing, "ideas": a.ideas }));
        assert_eq!(json!(ours), theirs["replies"][i], "reply {i}");
    }
}
