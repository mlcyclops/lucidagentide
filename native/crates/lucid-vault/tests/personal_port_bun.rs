// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The ports of the import and export modules against the real TypeScript ones, on the same made-up input. Needs Bun
//! (`LUCID_TEST_BUN`, else `bun` on PATH).

#![expect(clippy::unwrap_used, reason = "helpers of tests")]

mod common;
mod personal_zip;

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::Scratch;
use lucid_base::scanner_sidecar::{Limits, Scanner};
use lucid_vault::personal::adapters::{
    Conversation, Message, Role, Vendor, clean_grok_text, grok_time_ms, is_conversation_shard,
    parse_export,
};
use lucid_vault::personal::distiller::Extractor;
use lucid_vault::personal::export::{
    Build, Designation, build_cui_archive, build_vault, is_safe_url, locale_compare,
};
use lucid_vault::personal::importer::{Options, SCANNER_WAIT, Summary, gather, load_export_data};
use lucid_vault::personal::ops::Scope;
use lucid_vault::personal::unzip::{
    Unpacked, ZipError, list_zip_entries, read_all_zip_entries, read_zip_entries_matching,
    read_zip_entry,
};
use lucid_vault::personal::{Graph, Object, Text, Value, Which, json};
use personal_zip::zip;

/// One result per operation, from one TypeScript process.
fn ts(s: &Scratch, ops: &[(&str, Value)]) -> Vec<Value> {
    let ops = ops
        .iter()
        .map(|(name, arg)| Value::Array(vec![(*name).into(), arg.clone()]))
        .collect();
    let mut input = String::new();
    Value::Array(ops).write(&mut input);
    let file = s.0.join("input.json");
    fs::write(&file, input).unwrap();
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let mut command = Command::new(bun);
    command
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("diff/interop_personal_port.ts"))
        .arg(file)
        .env("HOME", &s.0)
        .env("LUCID_PERSONAL_DIR", &s.0)
        .env("LUCID_GUI_SETTINGS_FILE", s.0.join("lucid-gui.json"))
        .env_remove("LUCID_FIPS_REQUIRED")
        .env_remove("LUCID_MANAGED_CONFIG");
    let Some(Value::Array(results)) = json::parse(common::output(command).as_bytes()) else {
        unreachable!("the script prints a list");
    };
    results
}

fn written(value: &Value) -> String {
    let mut out = String::new();
    value.write(&mut out);
    out
}

/// Both sides as `JSON.stringify` writes them, with the input that gave them. A difference is shown where it is.
#[track_caller]
fn same(rust: &Value, typescript: &Value, what: &str) {
    let (rust, typescript) = (written(rust), written(typescript));
    if rust == typescript {
        return;
    }
    let at = rust
        .chars()
        .zip(typescript.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let around = |s: &str| {
        s.chars()
            .skip(at.saturating_sub(80))
            .take(200)
            .collect::<String>()
    };
    panic!(
        "{what}: differs at {at}\n  rust: {}\n  ts:   {}",
        around(&rust),
        around(&typescript)
    );
}

fn list<T>(items: impl IntoIterator<Item = T>) -> Value
where
    T: Into<Value>,
{
    Value::Array(items.into_iter().map(Into::into).collect())
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "small counts"
)]
fn number(n: usize) -> Value {
    Value::Number(n as f64)
}

// ── zip ──────────────────────────────────────────────────────────────────────

fn unpacked(result: Result<Vec<Unpacked>, ZipError>) -> Value {
    result.map_or_else(
        |_| "error".into(),
        |entries| {
            list(
                entries
                    .into_iter()
                    .map(|e| list([e.name, STANDARD.encode(e.data)])),
            )
        },
    )
}

fn unzipped(archive: &[u8]) -> Value {
    let listed = list_zip_entries(archive).map_or_else(
        |_| "error".into(),
        |entries| {
            list(entries.into_iter().map(|e| {
                Object::new()
                    .with("name", e.name)
                    .with("size", f64::from(e.size))
            }))
        },
    );
    let entry = match read_zip_entry(archive, "Conversations.JSON") {
        Ok(Some(data)) => STANDARD.encode(data).into(),
        Ok(None) => Value::Null,
        Err(_) => "error".into(),
    };
    Object::new()
        .with("list", listed)
        .with(
            "shards",
            unpacked(read_zip_entries_matching(archive, is_conversation_shard)),
        )
        .with("entry", entry)
        .with("all", unpacked(read_all_zip_entries(archive, 1000, None)))
        .into()
}

#[test]
fn archives_are_read_alike() {
    let s = Scratch::new("personal-port-zip");
    let long = b"conversation ".repeat(60);
    let sound = zip(&[
        ("a/", b"", 0),
        ("a/conversations.json", b"[1,2,3]", 8),
        ("a/b/CONVERSATIONS-002.json", b"[2]", 0),
        ("h\u{e9}llo \u{1F980}.txt", &long, 8),
        ("empty", b"", 8),
    ]);
    let mut bad_method = zip(&[("conversations.json", b"[]", 12)]);
    let mut archives = vec![
        sound.clone(),
        zip(&[]),
        std::mem::take(&mut bad_method),
        b"short".to_vec(),
        vec![0; 100],
        sound[..sound.len() - 1].to_vec(),
        [sound.clone(), b"a comment".to_vec()].concat(),
    ];
    // Cut the data of the deflated entry short.
    let mut cut = zip(&[("conversations.json", &long, 8)]);
    let at = cut
        .windows(4)
        .position(|w| w == 0x0201_4b50_u32.to_le_bytes())
        .unwrap();
    cut[at + 20..at + 24].copy_from_slice(&5_u32.to_le_bytes());
    archives.push(cut);
    let ops: Vec<(&str, Value)> = archives
        .iter()
        .map(|a| ("unzip", STANDARD.encode(a).into()))
        .collect();
    for (n, (archive, theirs)) in archives.iter().zip(ts(&s, &ops)).enumerate() {
        same(&unzipped(archive), &theirs, &format!("archive {n}"));
    }
}

// ── adapters ─────────────────────────────────────────────────────────────────

/// Exports as JSON text, each with a vendor hint or `null`.
const EXPORTS: &[(&str, Option<&str>)] = &[
    (
        r#"[{"title":"  spaced\u00a0","mapping":{"z":{"message":{"author":{"role":"user"},"create_time":5,"content":{"parts":["later",{"text":"part"},{"input_text":"in"},{"text":null,"input_text":"x"},7,null,""]}}},"a":{"message":{"author":{"role":"assistant"},"create_time":"2","content":"plain \ufeff"}},"b":{"message":{"author":{"role":"user"},"content":{"text":" obj "}}},"c":{"message":{"author":{"role":"user"},"content":{"parts":null}}},"d":{"message":{"author":{"role":"tool"},"content":"no"}},"10":{"message":{"author":{"role":"user"},"content":"ten"}},"2":{"message":{"author":{"role":"user"},"content":"two"}},"02":{"message":{"author":{"role":"user"},"content":"oh two"}}}},{"title":"","mapping":[]},{"title":7,"mapping":[{"message":{"author":{"role":"user"},"content":["a","b"]}}]},{"mapping":null},null,3]"#,
        None,
    ),
    (
        r#"[{"mapping":{"a":{"message":{"author":{"role":"user"},"content":"half \ud83d and \udc00 end"}}}}]"#,
        None,
    ),
    (
        r#"[{"name":" n ","chat_messages":[{"sender":"human","text":"  ","content":[{"type":"text","text":"from content"}]},{"sender":"system","text":"no"},{"sender":"assistant","content":"s"},{"sender":"human"},null]},{"name":null,"chat_messages":[]},{"chat_messages":"x"}]"#,
        None,
    ),
    (
        r#"[{"header":"Gemini Apps","title":"Prompted  the first"},{"header":"BARD","title":"asked:- - second"},{"header":"gemini","title":"Saidx not a verb"},{"header":"Gemini","title":"TALKED TO GEMINI about things"},{"header":"gemini","title":" prompted leading space"},{"header":"Gemini","title":"said a"},{"header":"Gemini","title":"q"},{"header":"x","title":"y"},{"header":"Gemini","title":"prompted_not"},{"header":"Gemini","title":"prompted\u00e9 accent"},null]"#,
        None,
    ),
    (
        r#"{"conversations":[{"conversation":{"title":" T "},"responses":[{"response":{"sender":"USER","id":"b","create_time":"2024-01-02T03:04:05.678901+02:30","message":"one<GROK:RENDER a=1/>two<grok:renderx/>\n\n\n\n<XAIARTIFACT>in\udc00side</xaiArtifact> <xaiArtifact open> <grok:render>x\ny</grok:render>z"}},{"sender":"assistant","create_time":{"$date":"2024-01-02"},"message":"bare"},{"response":null,"sender":"human","message":"null response","create_time":7},{"response":{"sender":"human","_id":"a","id":"z","create_time":{"$numberLong":1704160000000},"message":"numbered"}},{"response":{"sender":"bot","message":"no"}}]},{"responses":"x"}],"tasks":[]}"#,
        None,
    ),
    (r#"{"conversations":[],"media_posts":[]}"#, None),
    (r#"{"conversations":[]}"#, None),
    ("[]", None),
    ("[]", Some("openai")),
    ("{}", Some("openai")),
    ("[]", Some("grok")),
    (
        r#"[{"chat_messages":[{"sender":"human","text":"hinted"}]}]"#,
        Some("gemini"),
    ),
    (r#""text""#, None),
];

fn parsed(json_text: &str, hint: Option<&str>) -> Value {
    let data = json::parse(json_text.as_bytes()).expect(json_text);
    match parse_export(&data, hint.and_then(Vendor::parse)) {
        Err(error) => Object::new().with("error", error).into(),
        Ok(export) => {
            let conversations = list(export.conversations.into_iter().map(|c| {
                let messages = list(c.messages.into_iter().map(|m| {
                    Object::new()
                        .with("role", m.role.as_str())
                        .with("text", m.text)
                }));
                Object::new()
                    .with("title", c.title)
                    .with("messages", messages)
            }));
            Object::new()
                .with("vendor", export.vendor.as_str())
                .with("conversations", conversations)
                .into()
        }
    }
}

#[test]
fn exports_are_parsed_alike() {
    let s = Scratch::new("personal-port-parse");
    let long = format!(
        r#"[{{"chat_messages":[{{"sender":"human","text":"{}\ud83e\udd80 tail"}}]}}]"#,
        "x".repeat(31_999)
    );
    let mut cases: Vec<(&str, Option<&str>)> = EXPORTS.to_vec();
    cases.push((&long, None));
    let ops: Vec<(&str, Value)> = cases
        .iter()
        .map(|(json_text, hint)| {
            let hint = hint.map_or(Value::Null, Value::from);
            ("parse", list([Value::from(*json_text), hint]))
        })
        .collect();
    for ((json_text, hint), theirs) in cases.iter().zip(ts(&s, &ops)) {
        let what = json_text.get(..80).unwrap_or(json_text);
        same(&parsed(json_text, *hint), &theirs, what);
    }
}

const TIMES: &str = r#"[0,-1,1.5,"", "  12 ","2023-11-14T22:13:25Z","2023-11-14T22:13:25.5+05:45","2023-11-14","2023-11","not a date","2023-02-30T00:00:00Z",
        {"$date":1},{"$date":null},{"$date":{"$numberLong":"9"}},{"$numberLong":"x"},{"$numberLong":true},{"other":1},[],true,null]"#;
const TEXTS: &[&str] = &[
    "a<grok:render x>y</GROK:render>b",
    "<grok:rendered/>kept",
    "<xaiArtifact a>1</xaiArtifact><xaiArtifact>2</xaiArtifact>",
    "</xaiArtifact>loose<xaiArtifact>",
    "\n\n\n\n a \n\n\n\n\n b \u{feff}",
    "<grok:render >\n</grok:render>\u{85}",
    "<grok:render\u{e9}>kept</grok:render>",
];
const NAMES: &[&str] = &[
    "conversations.json",
    "Conversations-7.JSON",
    "a\\b\\conversations-001.json",
    "conversations-1.json.bak",
    "conversations -1.json",
    "xconversations.json",
    "conversations-\u{661}.json",
];
const URLS: &[&str] = &[
    "https://a.example/x?y=1#z",
    "HTTP://A",
    "http://",
    "https://a\u{a0}b",
    "https://a)b",
    "https://a(b",
    "https://a\u{2028}",
    "https://a\u{7f}",
    "https://\u{e9}",
    "ftp://a",
    " https://a",
    "https:/a",
    "https://a`b",
];
const WORDS: &[&str] = &[
    "zeta",
    "Zeta",
    "alpha",
    "Alpha",
    "ALPHA",
    "_index.md",
    "_CUI_COVER_SHEET.md",
    "_CUI_MANIFEST.json",
    "Behaviors/x-1.md",
    "Preferences/x-1.md",
    "a b",
    "a-b",
    "a_b",
    "ab",
    "a1",
    "a10",
    "a2",
    "1",
    "\u{e9}cole",
    "ecole",
    "Ecole",
    "\u{c9}cole",
    "eclair",
    "\u{f8}re",
    "ore",
    "ost",
    "\u{3b1}",
    "\u{430}",
    "\u{4e2d}",
    "a.b",
    "a,b",
    "a'b",
    "a\u{2019}b",
    "(a)",
    "#a",
    "+a",
    "$a",
    "~a",
    "na\u{ef}ve",
    "naive",
    "nb",
    "co-op",
    "coop",
    "cooq",
    "ss",
    "\u{df}",
    "SS",
    "sst",
    "sr",
    "st",
    "\u{df}a",
    "ae",
    "\u{e6}",
    "\u{c6}",
    "af",
    "oe",
    "\u{153}",
    "of",
    "d",
    "\u{111}",
    "\u{f0}",
    "e",
    "l",
    "\u{142}",
    "m",
    "\u{fe}",
    "z",
    "Stra\u{df}e",
    "Strasse",
    "strasse",
];

#[test]
fn the_small_helpers_agree() {
    let s = Scratch::new("personal-port-helpers");
    let Some(Value::Array(times)) = json::parse(TIMES.as_bytes()) else {
        unreachable!("a list")
    };
    let ops = [
        ("grokTime", Value::Array(times.clone())),
        ("cleanGrok", list(TEXTS.iter().copied())),
        ("shard", list(NAMES.iter().copied())),
        ("safeUrl", list(URLS.iter().copied())),
        ("sorted", list(WORDS.iter().copied())),
    ];
    let theirs = ts(&s, &ops);
    for (time, theirs) in times.iter().zip(match &theirs[0] {
        Value::Array(t) => t,
        _ => unreachable!("a list"),
    }) {
        same(&Value::Number(grok_time_ms(time)), theirs, &written(time));
    }
    same(
        &list(TEXTS.iter().map(|&t| clean_grok_text(&t.into()))),
        &theirs[1],
        "cleanGrokText",
    );
    same(
        &list(NAMES.iter().map(|n| is_conversation_shard(n))),
        &theirs[2],
        "isConversationShard",
    );
    same(
        &list(URLS.iter().map(|&u| is_safe_url(&u.into()))),
        &theirs[3],
        "isSafeUrl",
    );
    let mut sorted = WORDS.to_vec();
    sorted.sort_by(|a, b| locale_compare(a, b));
    same(&list(sorted), &theirs[4], "localeCompare");
}

// ── vault and archive ────────────────────────────────────────────────────────

const GRAPH: &str = r#"{"entities":[
 {"id":"00000000000000a1","name":"Éclair \u2014 tasting  notes (new) *bold* [x]","kind":"user:preference","trust_label":"trusted","confidence":0.9},
 {"id":"00000000000000a2","name":"eclair","kind":"user:preference","trust_label":"trusted","confidence":1},
 {"id":"00000000000000a3","name":"Zeta\u200b\u0007","kind":"user:preference","trust_label":"suspicious","confidence":null},
 {"id":"00000000000000a4","name":"!!!","kind":"user:skill","trust_label":"trusted"},
 {"id":"00000000000000a5","name":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\ud835\udc00 tail","kind":"user:goal","trust_label":"trusted","confidence":0.125},
 {"id":"abc","name":" -ﬁ①　x\ty- ","kind":"user:decision","trust_label":"trusted","confidence":0.3333333333333333},
 {"id":"00000000000000a7","name":"https://example.com/a?b=c","kind":"user:link","trust_label":"trusted","confidence":0.5},
 {"id":"00000000000000a8","name":"half \udc00 name","kind":"user:interest","trust_label":"trusted","confidence":0.6},
 {"id":"00000000000000a9","name":"odd","kind":"user:unknown","trust_label":"trusted","confidence":0.6},
 {"id":"00000000000000b1","name":"secret","kind":"user:behavior","trust_label":"trusted","confidence":0.7},
 {"id":"00000000000000b2","name":"nothing","kind":"user:personality","trust_label":"trusted","confidence":0.7}
],"facts":[
 {"id":"f1","entity_id":"00000000000000a1","statement":"likes \"quotes\" \\ back | pipe\nline\ttab\u202e","scope":"personal","trust_label":"trusted","confidence":0.005,"status":"active","source_session_id":"s`1`"},
 {"id":"f2","entity_id":"00000000000000a1","statement":"work too","scope":"work","trust_label":"trusted","confidence":0.995,"status":"active","source_session_id":""},
 {"id":"f3","entity_id":"00000000000000a2","statement":"plain","scope":"work","trust_label":"trusted","status":"active"},
 {"id":"f4","entity_id":"00000000000000a3","statement":"z \ud83d","scope":"personal","trust_label":"trusted","confidence":null,"status":"active"},
 {"id":"f5","entity_id":"00000000000000a4","statement":"s","scope":"personal","trust_label":"trusted","confidence":1,"status":"active"},
 {"id":"f6","entity_id":"00000000000000a5","statement":"g","scope":"personal","trust_label":"trusted","confidence":1,"status":"active"},
 {"id":"f7","entity_id":"abc","statement":"d","scope":"personal","trust_label":"trusted","confidence":1,"status":"active"},
 {"id":"f8","entity_id":"00000000000000a7","statement":"https://example.com/a?b=c","scope":"personal","trust_label":"trusted","confidence":0.5,"status":"active"},
 {"id":"f9","entity_id":"00000000000000a7","statement":"Saved link: https://x.example","scope":"personal","trust_label":"trusted","confidence":0.5,"status":"active"},
 {"id":"f10","entity_id":"00000000000000a8","statement":"i","scope":"work","trust_label":"trusted","confidence":0.6,"status":"active"},
 {"id":"f11","entity_id":"00000000000000a9","statement":"u","scope":"personal","trust_label":"trusted","confidence":0.6,"status":"active"},
 {"id":"f12","entity_id":"00000000000000b1","statement":"cui one","scope":"cui","trust_label":"trusted","confidence":0.7,"status":"active"},
 {"id":"f13","entity_id":"00000000000000b1","statement":"cui two","scope":"cui","trust_label":"trusted","confidence":0.7,"status":"active"},
 {"id":"f14","entity_id":"00000000000000b2","statement":"gone","scope":"personal","trust_label":"trusted","confidence":0.7,"status":"forgotten"}
],"links":[
 {"id":"l1","from_entity_id":"00000000000000a1","to_entity_id":"00000000000000a2","relation":"goes [with]"},
 {"id":"l2","from_entity_id":"00000000000000a1","to_entity_id":"00000000000000b2","relation":"to a forgotten one"},
 {"id":"l3","from_entity_id":"00000000000000b1","to_entity_id":"00000000000000b1","relation":"self"}
]}"#;

fn built(build: &Build, manifest: Option<&str>) -> Value {
    let files = list(build.files.iter().map(|f| {
        Object::new()
            .with("path", f.path.as_str())
            .with("content", f.content.as_str())
    }));
    let summary = &build.summary;
    let mut out = Object::new()
        .with("entities", number(summary.entities))
        .with("facts", number(summary.facts))
        .with("files", number(summary.files))
        .with("scopes", list(summary.scopes.iter().map(|s| s.as_str())))
        .with("includedCui", summary.included_cui)
        .with("payloadSha256", summary.payload_sha256.as_str());
    if let Some(manifest) = manifest {
        out.set("manifestSha256", manifest);
    }
    Object::new()
        .with("files", files)
        .with("summary", out)
        .into()
}

#[test]
fn the_vault_and_the_archive_are_the_same_bytes() {
    let s = Scratch::new("personal-port-vault");
    let graph = Graph::decode(GRAPH.as_bytes(), Which::Main).unwrap();
    let raw = json::parse(GRAPH.as_bytes()).unwrap();
    let now = "2026-06-19T00:00:00.000Z";
    let scopes: [&[Scope]; 4] = [
        &[Scope::Personal, Scope::Work],
        &[Scope::Work],
        &[Scope::Cui, Scope::Personal, Scope::Work],
        &[],
    ];
    let designations = [
        "{}",
        r#"{"banner":"  CUI//SP-PRVCY ","categories":["CUI//A_[1]","B"],"designatingAgency":"Agency (X)","controlledBy":"","poc":"a+b@example.com","disseminationControls":["NOFORN","FED-CON"],"decontrol":"2030-01-01","recordsSchedule":"GRS 4.2","disposition":"TEMPORARY","retention":"3 \"years\"\u0001\ud800","reviewer":"R"}"#,
        r#"{"banner":"   ","categories":[],"disseminationControls":[]}"#,
    ];
    let mut ops: Vec<(&str, Value)> = scopes
        .iter()
        .map(|scopes| {
            let scopes = list(scopes.iter().map(|s| s.as_str()));
            ("vault", list([raw.clone(), scopes, now.into()]))
        })
        .collect();
    ops.extend(designations.iter().map(|d| {
        let d = json::parse(d.as_bytes()).unwrap();
        ("archive", list([raw.clone(), now.into(), d]))
    }));
    let theirs = ts(&s, &ops);
    for (scopes_of, theirs) in scopes.iter().zip(&theirs) {
        let ours = built(&build_vault(&graph, scopes_of, now), None);
        same(&ours, theirs, &format!("vault {scopes_of:?}"));
    }
    for (designation, theirs) in designations.iter().zip(theirs.iter().skip(scopes.len())) {
        let Some(Value::Object(object)) = json::parse(designation.as_bytes()) else {
            unreachable!("an object")
        };
        let designation_of = Designation::from_json(&object).unwrap();
        let archive = build_cui_archive(&graph, now, &designation_of);
        let ours = built(&archive.build, Some(&archive.manifest_sha256));
        same(&ours, theirs, designation);
    }
}

// ── loading ──────────────────────────────────────────────────────────────────

#[test]
fn an_export_is_loaded_alike() {
    let s = Scratch::new("personal-port-load");
    let put = |name: &str, body: &[u8]| {
        let path = s.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
    };
    put("shards/conversations-1.json", b"[1]");
    put("shards/Conversations-0.json", b"[0]");
    put("shards/conversations-2.json", b"nonsense");
    put("shards/conversations.json", b"{\"not\":\"an array\"}");
    put("empty-shards/conversations.json", b"[]");
    put("named/MYACTIVITY.json", b"[\"named\"]");
    put("named/other.json", b"[]");
    put("lone/x.JSON", b"[\"lone\"]");
    put("two/a.json", b"[]");
    put("two/b.json", b"[]");
    put("none/readme.txt", b"hi");
    put("bytes.json", b"[\"a\xFFb\"]");
    put("bom.json", b"\xEF\xBB\xBF[]");
    put(
        "dir.zip/conversations.json",
        b"[\"a folder named like a zip\"]",
    );
    put(
        "in-zip/export.zip",
        &zip(&[
            ("x/conversations-001.json", b"[1]", 8),
            ("x/conversations-000.json", b"[0]", 0),
        ]),
    );
    put(
        "named.zip",
        &zip(&[("d/prod-grok-backend.json", b"{\"a\":1}", 8)]),
    );
    put(
        "bad-shards.zip",
        &zip(&[("conversations.json", b"nonsense", 0)]),
    );
    put("nothing.zip", &zip(&[("a.txt", b"x", 0)]));
    put("junk.zip", b"junk");
    let paths = [
        "shards",
        "empty-shards",
        "named",
        "lone",
        "two",
        "none",
        "bytes.json",
        "bom.json",
        "dir.zip",
        "in-zip",
        "named.zip",
        "bad-shards.zip",
        "nothing.zip",
        "junk.zip",
        "absent",
    ];
    let full: Vec<String> = paths
        .iter()
        .map(|p| s.0.join(p).to_str().unwrap().to_owned())
        .collect();
    let ops: Vec<(&str, Value)> = full.iter().map(|p| ("load", p.as_str().into())).collect();
    for ((name, path), theirs) in paths.iter().zip(&full).zip(ts(&s, &ops)) {
        let ours: Value = match load_export_data(Path::new(path)) {
            Ok(data) => Object::new().with("ok", true).with("data", data).into(),
            Err(mut error) => {
                // A damaged archive has its own message on each side.
                if error.starts_with("Couldn't read that .zip: ") {
                    error.truncate("Couldn't read that .zip: ".len());
                }
                Object::new().with("ok", false).with("error", error).into()
            }
        };
        same(&ours, &theirs, name);
    }
}

// ── import ───────────────────────────────────────────────────────────────────

const SAID: &[&[&str]] = &[
    &[
        "I prefer Rust and I like vim. I use Docker, I decided to go with Postgres!",
        "   ",
        "my goal is to ship v1 and remember that the demo is on Friday",
    ],
    &[
        "I love Rust. Call me Sam; I'm a platform engineer, see https://example.com/notes/rust",
        "I always write tests first",
        "I hate flaky builds and I'm working on a Docker cache",
    ],
];

/// What an import left, without ids.
fn learned(graph: &Graph, summary: &Summary) -> Value {
    let name = |id: &Text| {
        graph
            .entities
            .iter()
            .find(|e| e.id() == id)
            .map_or_else(Text::default, |e| e.name().clone())
    };
    let field = |o: &Object, key: &str| o.get(key).cloned().unwrap_or_default();
    Object::new()
        .with(
            "summary",
            list(
                [
                    summary.conversations,
                    summary.messages,
                    summary.learned,
                    summary.blocked,
                    summary.skipped,
                ]
                .map(number),
            ),
        )
        .with(
            "entities",
            list(graph.entities.iter().map(|e| {
                list(["name", "kind", "trust_label", "confidence"].map(|k| field(&e.0, k)))
            })),
        )
        .with(
            "facts",
            list(graph.facts.iter().map(|f| {
                let mut row = vec![Value::String(name(f.entity_id()))];
                row.extend(
                    [
                        "statement",
                        "scope",
                        "confidence",
                        "source_session_id",
                        "source_run_id",
                    ]
                    .map(|k| field(&f.0, k)),
                );
                Value::Array(row)
            })),
        )
        .with(
            "links",
            list(graph.links.iter().map(|l| {
                list([
                    name(l.from_entity_id()),
                    name(l.to_entity_id()),
                    l.relation().clone(),
                ])
            })),
        )
        .into()
}

#[test]
fn an_import_remembers_the_same_graph() {
    let s = Scratch::new("personal-port-import");
    let conversations: Vec<Conversation> = SAID
        .iter()
        .map(|said| Conversation {
            title: "made up".into(),
            messages: said
                .iter()
                .map(|&t| Message {
                    role: Role::User,
                    text: t.into(),
                })
                .collect(),
        })
        .collect();
    let raw = list(conversations.iter().map(|c| {
        let messages = list(c.messages.iter().map(|m| {
            Object::new()
                .with("role", m.role.as_str())
                .with("text", m.text.clone())
        }));
        Object::new()
            .with("title", c.title.clone())
            .with("messages", messages)
    }));
    let caps = [None, Some(3)];
    let folders: Vec<Value> = (0..caps.len())
        .map(|n| {
            let folder = s.0.join(format!("ts-{n}"));
            fs::create_dir(&folder).unwrap();
            folder.to_str().unwrap().into()
        })
        .collect();
    let ops: Vec<(&str, Value)> = caps
        .iter()
        .zip(folders)
        .map(|(cap, folder)| {
            let cap = cap.map_or(Value::Null, number);
            ("import", list([folder, raw.clone(), cap]))
        })
        .collect();

    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap();
    let env = std::env::vars()
        .filter(|(k, _)| k != "LUCID_SCANNER_DIR" && k != "LUCID_SCANNER_BESIDE")
        .collect();
    let scanner = Scanner::new(env, repo.to_string_lossy(), Limits::default());
    for (cap, theirs) in caps.iter().zip(ts(&s, &ops)) {
        let heuristic = Extractor::Heuristic;
        let options = Options {
            vendor: Vendor::OpenAi,
            scope: Scope::Work,
            extractor: &heuristic,
            max_messages: *cap,
            cancel: None,
            halt: None,
            scanner_wait: SCANNER_WAIT,
            done: &HashSet::new(),
        };
        let mut graph = Graph::new(Which::Main);
        let summary = gather(&scanner, &conversations, &options, |_| {})
            .remember(&mut graph)
            .unwrap();
        let ours = learned(&graph, &summary);
        assert!(summary.learned > 5, "{summary:?}");
        same(&ours, &theirs, &format!("cap {cap:?}"));
    }
}
