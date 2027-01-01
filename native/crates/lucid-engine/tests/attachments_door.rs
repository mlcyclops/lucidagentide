// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `attachments` behind the front door, compared with `desktop/attachments.ts` run by bun on the same
//! uploads: the answers, the staged folders and what the TypeScript readers make of them. The gate is the Python
//! scanner of this checkout. The stand-in for the TypeScript engine answers the two internal calls of the group with
//! the real `desktop/internal_routes.ts`.

#![cfg(unix)]

mod common;
use std::collections::{BTreeMap, HashMap};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::{Conn, Folder, SmallEngine, bun, prove, repo, who};
use lucid_engine::attachments::Attachments;
use lucid_engine::engine::{Engine, EngineState, Identity};
use lucid_engine::internal::InternalCalls;
use lucid_engine::local::Local;
use lucid_engine::owner_switch::OwnerSwitch;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";
const INTERNAL: &str = "internal-token-of-this-start-0123";
static STARTED: AtomicUsize = AtomicUsize::new(0);

/// `desktop/internal_routes.ts` on one call.
const INTERNAL_TS: &str = r#"
console.log = console.error;
const { handleInternal } = await import("./desktop/internal_routes.ts");
const { pdfTextReply } = await import("./desktop/attachments.ts");
const { path, token, body } = await Bun.stdin.json();
const events = [];
const calls = { token, pdfText: pdfTextReply, securityEvent: (e) => events.push(e), currentSession: () => ({ sessionId: "sess-1", stored: true, ui: "agent", notes: [] }) };
const r = await handleInternal(new Request("http://127.0.0.1" + path, { method: "POST", headers: { "x-lucid-internal": token }, body }), path, calls);
const out = JSON.stringify({ status: r.status, answer: await r.text(), events });
await new Promise((done) => process.stdout.write(out, done));
process.exit(0);
"#;

/// The upload handler of `desktop/dev.ts` over the real module and the real scanner.
const STAGE_TS: &str = r#"
console.log = console.error;
const a = await import("./desktop/attachments.ts");
const { managedAttachmentPolicy } = await import("./desktop/managed_config.ts");
const { ScannerClient } = await import("./harness/security/scanner_client.ts");
const { scanAndDecideLarge } = await import("./harness/security/large_scan.ts");
const { root, managed, bodies, python } = await Bun.stdin.json();
if (python) process.env.SCANNER_PYTHON = python;
const scanner = new ScannerClient({ timeoutMs: 8000 });
scanner.start();
const policy = managedAttachmentPolicy(managed);
const events = [];
const deps = {
  root, policy,
  scan: async (text) => { const d = await scanAndDecideLarge(scanner, text); return { block: d.block, reason: d.reason, types: [...new Set(d.findings.map((f) => f.type))] }; },
  audit: ({ name, reason }) => events.push(`${name}: ${reason}`.slice(0, 200)),
};
const refuse = (error) => ({ ok: false, error, data: { ok: false, error } });
const answer = async (raw) => {
  if (!policy.enabled) return refuse(a.ATTACH_DISABLED);
  const maxB64 = Math.ceil(policy.bytes / 3) * 4;
  const max = maxB64 + 64 * 1024;
  if (Buffer.byteLength(raw) > max) return refuse(`That request is over the ${max >= 1024 * 1024 ? `${Math.round(max / (1024 * 1024))} MB` : `${Math.round(max / 1024)} KB`} limit.`);
  let read;
  try { read = JSON.parse(raw); } catch { return refuse("That request was not JSON."); }
  const b = read && typeof read === "object" && !Array.isArray(read) ? read : {};
  const name = typeof b.name === "string" ? b.name : "";
  let b64 = typeof b.dataBase64 === "string" ? b.dataBase64 : "";
  if (b64.startsWith("data:")) b64 = b64.slice(b64.indexOf(",") + 1);
  if (!name) return refuse("Send { name, dataBase64 }.");
  if (b64.length > maxB64 + 4) return refuse(`That file is over the ${Math.round(policy.bytes / (1024 * 1024))} MB limit for one file.`);
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(b64) || b64.length % 4 === 1) return refuse("That file's data was not valid base64.");
  const r = await a.stageAttachment({ name, data: Buffer.from(b64, "base64"), ...(typeof b.sourcePath === "string" ? { sourcePath: b.sourcePath } : {}) }, deps);
  return { ok: r.ok, data: r, ...(r.ok ? {} : { error: r.error }) };
};
const answers = [];
for (const raw of bodies) answers.push(await answer(raw));
await new Promise((done) => process.stdout.write(JSON.stringify({ answers, events }), done));
process.exit(0);
"#;

/// What the TypeScript readers make of the staged folders of each root, and the removal by `removeStagedAttachment`.
const READ_TS: &str = r#"
console.log = console.error;
const a = await import("./desktop/attachments.ts");
const { asks } = await Bun.stdin.json();
const out = [];
for (const { root, ids, send, remove } of asks) {
  const described = a.describeStaged(root, ids);
  const block = send ? await a.attachmentsPromptBlock(send, { root, scan: async () => ({ block: false, reason: "clean" }) }) : null;
  out.push({ described, block, removed: (remove ?? []).map((id) => a.removeStagedAttachment(root, id)) });
}
await new Promise((done) => process.stdout.write(JSON.stringify(out), done));
"#;

const SWEEP_TS: &str = r#"
const { sweepAttachments } = await import("./desktop/attachments.ts");
const { root, now, days } = await Bun.stdin.json();
console.log(JSON.stringify(sweepAttachments(root, { now, retentionDays: days })));
"#;

#[derive(Default)]
struct Stand {
    /// The path, body and recorded events of each internal call.
    calls: Mutex<Vec<(String, Value, Value)>>,
}

impl Stand {
    fn events(&self) -> Vec<Value> {
        let calls = self.calls.lock().expect("lock poisoned");
        calls
            .iter()
            .flat_map(|(_, _, events)| events.as_array().cloned().unwrap_or_default())
            .collect()
    }

    async fn serve(self: Arc<Self>, mut c: Conn, who: Identity) {
        if !prove(&mut c, &who).await {
            return;
        }
        while let Some(head) = c.head().await {
            let body = String::from_utf8(c.body(&head).await).expect("UTF-8");
            let path = head.split(' ').nth(1).expect("a path").to_owned();
            let input = json!({ "path": path, "token": INTERNAL, "body": body });
            let ran = tokio::task::spawn_blocking(move || bun(INTERNAL_TS, &input))
                .await
                .expect("bun ran");
            let (status, answer) = (
                ran["status"].as_u64().expect("a status"),
                ran["answer"].as_str().expect("an answer"),
            );
            self.calls.lock().expect("lock poisoned").push((
                path,
                serde_json::from_str(&body).expect("JSON"),
                ran["events"].clone(),
            ));
            c.send(format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{answer}",
                answer.len()
            ))
            .await;
        }
    }
}

struct Front {
    addr: SocketAddr,
    stand: Arc<Stand>,
    group: Arc<Attachments>,
    home: PathBuf,
    folder: Folder,
    engine: watch::Sender<EngineState>,
    _engine: SmallEngine,
}

impl Front {
    async fn start(managed: Option<&Value>, python: Option<&str>) -> Self {
        let folder = Folder::new();
        let home = folder.0.join("home");
        std::fs::create_dir_all(&home).expect("made");
        let variable = managed.map(|policy| {
            let file = folder.0.join("policy.json");
            std::fs::write(&file, policy.to_string()).expect("written");
            file
        });
        let sources = PolicySources {
            machine: folder.0.join("no-machine-policy.json"),
            variable,
            registry: GroupPolicy::Absent,
        };
        let mut env = HashMap::from([
            (
                "PATH".to_owned(),
                std::env::var("PATH").expect("a search path"),
            ),
            (
                "LUCID_SCANNER_DIR".to_owned(),
                repo()
                    .join("scanner-sidecar")
                    .to_str()
                    .expect("UTF-8")
                    .to_owned(),
            ),
        ]);
        if let Some(python) = python {
            env.insert("SCANNER_PYTHON".to_owned(), python.to_owned());
        }
        let stand = Arc::new(Stand::default());
        let file = folder
            .0
            .join(format!("{}.sock", STARTED.fetch_add(1, Ordering::Relaxed)));
        let it = who();
        let (serving, identity) = (Arc::clone(&stand), it.clone());
        let engine = SmallEngine::on_file(&file, move |c| {
            Arc::clone(&serving).serve(c, identity.clone())
        });
        let (running, mut lifeline) = Engine::started(&file, std::process::id(), it);
        tokio::spawn(async move {
            while let Some(yes) = lifeline.asked().await {
                let _ = yes.send(());
            }
        });
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("binds");
        let addr = listener.local_addr().expect("bound");
        let (state, watched) = watch::channel(EngineState::Up(running));
        let owners = OwnerTable::embedded()
            .with_owners(r#"{"attachments":"rust"}"#)
            .expect("a table");
        let (_, owners) = watch::channel(owners);
        let calls = InternalCalls::new(watched.clone(), addr.port(), INTERNAL);
        let group = Arc::new(Attachments::new(&home, &folder.0, env, sources, calls));
        let local: Arc<dyn Local> = Arc::<Attachments>::clone(&group);
        let door = FrontDoor::new(addr.port(), watched, owners, Limits::default())
            .with_locals(TOKEN.to_owned(), vec![local]);
        tokio::spawn(door.serve(listener));
        Self {
            addr,
            stand,
            group,
            home,
            folder,
            engine: state,
            _engine: engine,
        }
    }

    fn root(&self) -> PathBuf {
        self.home.join(".omp").join("attachments")
    }

    async fn send(&self, method: &str, path: &str, token: &str, body: &str) -> (u16, Vec<u8>) {
        let addr = self.addr;
        let (status, _, body) = Conn::open(addr)
            .await
            .ask(format!(
                "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ))
            .await;
        (status, body)
    }

    async fn json(&self, method: &str, path: &str, body: &str) -> Value {
        let (status, body) = self.send(method, path, TOKEN, body).await;
        assert_eq!(status, 200, "{path}: {}", String::from_utf8_lossy(&body));
        serde_json::from_slice(&body).expect("JSON")
    }
}

fn upload(name: &str, data: &[u8]) -> String {
    json!({ "name": name, "dataBase64": STANDARD.encode(data) }).to_string()
}

fn raw(name: &str, b64: &str) -> String {
    json!({ "name": name, "dataBase64": b64 }).to_string()
}

fn times(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if key == "createdAt" {
                    *inner = "AT".into();
                } else {
                    times(inner);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(times),
        _ => {}
    }
}

/// `value` with `root` as `ROOT`, and the random ids and the times of day as fixed words.
fn plain(value: &Value, root: &Path) -> Value {
    let text = value
        .to_string()
        .replace(root.to_str().expect("UTF-8"), "ROOT");
    let mut out = String::with_capacity(text.len());
    let mut left = &*text;
    while let Some(at) = left.find("att-") {
        out.push_str(&left[..at]);
        let hex = left[at + 4..]
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(left.len() - at - 4);
        out.push_str(if hex == 18 {
            "ID"
        } else {
            &left[at..at + 4 + hex]
        });
        left = &left[at + 4 + hex..];
    }
    out.push_str(left);
    // `ROOT/2026-01-02/ID`
    while let Some(at) = out.find("ROOT/2") {
        out.replace_range(at + 5..at + 15, "DAY");
    }
    let mut value: Value = serde_json::from_str(&out).expect("still JSON");
    times(&mut value);
    value
}

/// The files of the staged folder of an upload's answer, the record with its id and time taken out, byte for byte
/// otherwise.
fn files(answer: &Value) -> Option<BTreeMap<String, Vec<u8>>> {
    let attachment = &answer["data"]["attachment"];
    let staged = Path::new(attachment["stagedPath"].as_str()?);
    let dir = staged.parent().expect("a folder");
    let id = attachment["id"].as_str().expect("an id");
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(dir).expect("the folder").flatten() {
        let name = entry.file_name().into_string().expect("UTF-8");
        let mut data = std::fs::read(entry.path()).expect("read");
        if name == "meta.json" {
            let text = String::from_utf8(data).expect("UTF-8").replace(id, "ID");
            let at = text.find("\"createdAt\": \"").expect("a time") + 14;
            assert_eq!(&text[at + 10..at + 11], "T", "{text}");
            data = format!("{}AT{}", &text[..at], &text[at + 24..]).into_bytes();
        }
        files.insert(name, data);
    }
    Some(files)
}

/// Every file and folder under `root`, each with its content.
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(at).expect("a folder").flatten() {
            let path = entry.path();
            let name = path
                .strip_prefix(root)
                .expect("under")
                .display()
                .to_string();
            let kind = entry.file_type().expect("a kind");
            if kind.is_dir() {
                out.insert(name, "dir".to_owned());
                walk(root, &path, out);
            } else if kind.is_symlink() {
                out.insert(name, "link".to_owned());
            } else {
                out.insert(name, std::fs::read_to_string(&path).unwrap_or_default());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

const PDF: &str = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj\n4 0 obj<</Length 44>>stream\nBT /F1 12 Tf 10 100 Td (Hello PDF) Tj ET\nendstream endobj\n5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";

/// A Word, an Excel and a `PowerPoint` package, written by the engine's own zip writer.
const PACKAGES: &str = r#"
const { zipEntries } = await import("./harness/kb/zip.ts");
const parts = await Bun.stdin.json();
process.stdout.write(JSON.stringify(parts.map(([name, xml]) => zipEntries([{ name, data: Buffer.from(xml) }]).toString("base64"))));
"#;

fn uploads() -> Vec<String> {
    let packages = bun(
        PACKAGES,
        &json!([
            [
                "word/document.xml",
                "<w:document><w:body><w:p><w:r><w:t>Words of a document &amp; more</w:t></w:r></w:p></w:body></w:document>"
            ],
            [
                "xl/worksheets/sheet1.xml",
                "<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>cell</t></is></c></row></sheetData></worksheet>"
            ],
            [
                "ppt/slides/slide1.xml",
                "<p:sld><p:cSld><a:p><a:r><a:t>a slide</a:t></a:r></a:p></p:cSld></p:sld>"
            ],
        ]),
    );
    let package = |i: usize| {
        STANDARD
            .decode(packages[i].as_str().expect("base64"))
            .expect("bytes")
    };
    let (docx, xlsx, pptx) = (package(0), package(1), package(2));
    let large = "a line of a large file\n".repeat(20_000);
    let late = format!("{large}and\u{e0041} a tag");
    let long_name = format!("{}.txt", "x".repeat(200));
    let pair_name = format!("{}🦀🦀.md", "y".repeat(116));
    let mut out = vec![
        upload("notes.txt", b"plain words\r\nand more"),
        upload("  some/folder\\My   <file>?.MD  ", b"# heading"),
        upload("CON.txt", b"device"),
        upload("text.txt", b"a file called text.txt"),
        upload("Meta.JSON", b"{}"),
        upload("name\u{200b}\u{202e}.txt", b"hidden in the name"),
        upload(&long_name, b"long"),
        upload(&pair_name, b"pair"),
        upload("..", b"x"),
        upload("", b"x"),
        upload("tool.EXE", b"x"),
        upload("old.doc", b"x"),
        upload("LICENSE", b"no extension"),
        upload("odd.zzz", b"unknown extension"),
        upload("image.png", &[0x89, b'P', 0, 1, 2]),
        upload("empty.txt", b""),
        upload("nul.bin", b"a\0b"),
        upload("latin1.txt", b"caf\xe9"),
        upload("bom.csv", "\u{feff}\u{feff}a,b".as_bytes()),
        upload("zero.md", "in\u{200b}vis\u{200d}ible \u{2067}text\u{2069} \u{1f468}\u{200d}\u{1f469}".as_bytes()),
        upload("tags.txt", "hidden \u{e0041}\u{e0042} words".as_bytes()),
        upload("homoglyph.txt", "p\u{430}ypal".as_bytes()),
        upload("private.txt", "a \u{e000} mark".as_bytes()),
        upload("format.txt", "a \u{2062} mark".as_bytes()),
        upload("large.log", large.as_bytes()),
        upload("late.log", late.as_bytes()),
        upload("doc.docx", &docx),
        upload("book.xlsx", &xlsx),
        upload("deck.pptx", &pptx),
        upload("broken.docx", b"not a zip"),
        upload("cut.xlsx", &xlsx[..xlsx.len() - 9]),
        upload("page.pdf", PDF.as_bytes()),
        upload("fake.pdf", b"words"),
        upload("empty.pdf", b"%PDF-1.4\n"),
        json!({ "name": "from.txt", "dataBase64": "aGk=", "sourcePath": "  /home/user/from.txt \u{a0}" }).to_string(),
        json!({ "name": "far.txt", "dataBase64": "aGk=", "sourcePath": format!("/{}", "p".repeat(2000)) }).to_string(),
        json!({ "name": "blank.txt", "dataBase64": "aGk=", "sourcePath": "   " }).to_string(),
        raw("url.txt", "data:text/plain;base64,aGk="),
        raw("url-bare.txt", "data:aGk="),
        json!({ "name": 7, "dataBase64": "aGk=" }).to_string(),
        json!({ "name": "none.txt" }).to_string(),
        "[1]".to_owned(),
        "null".to_owned(),
        "{".to_owned(),
    ];
    for b64 in [
        "", "=", "==", "===", "QQ", "QQ=", "QQ==", "QR", "Q", "QUJD", "QUJDRA", "QUJDRA=",
        "QUJDQ=", "QUJDQ==", "AB=C", "AB CD", "ab-_", "QUJD\n", "é",
    ] {
        out.push(raw("b64.txt", b64));
    }
    out
}

#[tokio::test]
async fn staged_files_are_those_of_typescript_and_the_typescript_readers_take_them() {
    let front = Front::start(None, None).await;
    let other = Folder::new();
    let bodies = uploads();
    let theirs_root = other.0.join("attachments");
    let theirs = bun(
        STAGE_TS,
        &json!({ "root": theirs_root, "managed": null, "bodies": bodies }),
    );
    let (mut ids, mut their_ids, mut kept) = (Vec::new(), Vec::new(), 0);
    for (i, body) in bodies.iter().enumerate() {
        let ours = front.json("POST", "/api/attachments", body).await;
        let theirs = &theirs["answers"][i];
        let label: String = body.chars().take(80).collect();
        assert_eq!(
            plain(&ours, &front.root()),
            plain(theirs, &theirs_root),
            "{label}"
        );
        assert_eq!(files(&ours), files(theirs), "{label}");
        if let Some(id) = ours["data"]["attachment"]["id"].as_str() {
            kept += 1;
            ids.push(id.to_owned());
            their_ids.push(theirs["data"]["attachment"]["id"].clone());
        }
    }
    assert!(kept > 25, "{kept}");
    // Every refused file is gone: the folders are those of the kept ones.
    for root in [front.root(), theirs_root.clone()] {
        let folders = tree(&root)
            .keys()
            .filter(|k| k.matches('/').count() == 1)
            .count();
        assert_eq!(folders, kept, "{}", root.display());
    }
    // One event for each block of the scan, as the engine records it.
    let events: Vec<Value> = front.stand.events();
    let reasons: Vec<&str> = events.iter().filter_map(|e| e["reason"].as_str()).collect();
    let their_reasons: Vec<&str> = theirs["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(reasons, their_reasons);
    assert!(reasons.len() >= 3, "{reasons:?}");
    for event in &events {
        assert_eq!(
            [
                &event["category"],
                &event["type"],
                &event["decision"],
                &event["severity"],
                &event["tool"],
                &event["sessionId"]
            ],
            [
                "scanner",
                "scanner_block",
                "block",
                "high",
                "attachment",
                "sess-1"
            ]
        );
    }

    read_and_removed_alike(&front, &theirs_root, &ids, &their_ids).await;
}

#[expect(clippy::missing_assert_message, reason = "the asserts of one test")]
/// The readers of the TypeScript engine on what each side staged, then the routes that read and remove it.
async fn read_and_removed_alike(
    front: &Front,
    theirs_root: &Path,
    ids: &[String],
    their_ids: &[Value],
) {
    // The readers of the TypeScript engine, on what each side staged.
    let send = |ids: &[Value]| ids[ids.len() - 10..].to_vec();
    let mut wanted: Vec<Value> = ids.iter().map(|id| json!(id)).collect();
    wanted.extend([json!("att-missing"), json!("../x"), json!(5), json!(ids[0])]);
    let mut their_wanted = their_ids.to_vec();
    their_wanted.extend([
        json!("att-missing"),
        json!("../x"),
        json!(5),
        their_ids[0].clone(),
    ]);
    let ours_sent: Vec<Value> = ids.iter().map(|id| json!(id)).collect();
    let read = bun(
        READ_TS,
        &json!({ "asks": [
            { "root": front.root(), "ids": wanted, "send": send(&ours_sent) },
            { "root": theirs_root, "ids": their_wanted, "send": send(their_ids) },
        ] }),
    );
    let described = front
        .json(
            "POST",
            "/api/attachments/describe",
            &json!({ "ids": wanted }).to_string(),
        )
        .await;
    assert_eq!(described["data"]["ok"], true);
    assert_eq!(
        described["data"]["attachments"],
        read[0]["described"]["attachments"]
    );
    assert_eq!(
        described["data"]["missing"],
        read[0]["described"]["missing"]
    );
    assert_eq!(read[0]["block"]["ok"], true, "{}", read[0]["block"]);
    assert_eq!(plain(&read[0], &front.root()), plain(&read[1], theirs_root));

    // Removal, here and there.
    let gone = [ids[0].as_str(), ids[0].as_str(), "att-missing", "../.."];
    let theirs_gone = [
        their_ids[0].clone(),
        their_ids[0].clone(),
        json!("att-missing"),
        json!("../.."),
    ];
    let removed = bun(
        READ_TS,
        &json!({ "asks": [{ "root": theirs_root, "ids": [], "remove": theirs_gone }] }),
    );
    for (i, id) in gone.iter().enumerate() {
        let answer = front
            .json(
                "POST",
                "/api/attachments/remove",
                &json!({ "id": id }).to_string(),
            )
            .await;
        assert_eq!(
            answer,
            json!({ "ok": true, "data": { "removed": removed[0]["removed"][i] } }),
            "{id}"
        );
    }
    assert_eq!(
        tree(&front.root()).len(),
        tree(theirs_root).len(),
        "the same is left"
    );
    for body in ["[]", "{}", "5", r#"{"id":5}"#] {
        let answer = front.json("POST", "/api/attachments/remove", body).await;
        assert_eq!(answer["data"]["removed"], false, "{body}");
    }
    for path in ["/api/attachments/remove", "/api/attachments/describe"] {
        for body in ["null", "{"] {
            let (status, answer) = front.send("POST", path, TOKEN, body).await;
            assert_eq!(status, 500, "{path} {body}");
            assert_eq!(
                serde_json::from_slice::<Value>(&answer).expect("JSON"),
                json!({ "ok": false, "error": "internal error" })
            );
        }
    }
}

#[tokio::test]
async fn a_scanner_that_cannot_run_refuses_the_file() {
    let front = Front::start(None, Some("/nowhere/python")).await;
    let other = Folder::new();
    let body = upload("clean.txt", b"nothing to see");
    let theirs = bun(
        STAGE_TS,
        &json!({ "root": other.0.join("a"), "managed": null, "bodies": [body], "python": "/nowhere/python" }),
    );
    let ours = front.json("POST", "/api/attachments", &body).await;
    for answer in [&ours, &theirs["answers"][0]] {
        assert_eq!(answer["ok"], false);
        assert_eq!(answer["data"]["blocked"], true);
        let error = answer["error"].as_str().expect("an error");
        assert!(
            error.starts_with(
                "clean.txt was blocked by the security scan: fail-closed: scan unavailable ("
            ),
            "{error}"
        );
    }
    let left = tree(&front.root());
    assert_eq!(left.len(), 1, "only the day folder: {left:?}");
    assert_eq!(front.stand.events().len(), 1);
}

#[tokio::test]
async fn a_pdf_is_refused_while_its_reader_cannot_be_asked() {
    let front = Front::start(None, None).await;
    front
        .engine
        .send(EngineState::Down("it is starting".to_owned()))
        .expect("watched");
    let answer = front
        .json("POST", "/api/attachments", &upload("a.pdf", PDF.as_bytes()))
        .await;
    let error = answer["error"].as_str().expect("an error");
    assert!(
        error.starts_with(
            "a.pdf was not added: its text could not be read (the TypeScript engine was not asked"
        ),
        "{error}"
    );
    assert_eq!(tree(&front.root()).len(), 1);
}

#[tokio::test]
async fn the_policy_bounds_the_size_before_anything_is_decoded() {
    let managed = json!({ "security": { "attachments": { "maxBytes": 2048, "maxFiles": 3, "retentionDays": 2 } } });
    let front = Front::start(Some(&managed), None).await;
    let other = Folder::new();
    assert_eq!(
        front.json("GET", "/api/attachments/policy", "").await,
        json!({ "ok": true, "data": { "enabled": true, "files": 3, "bytes": 2048, "retentionDays": 2 } })
    );
    let bodies = [
        upload("fits.txt", &[b'a'; 2048]),
        upload("byte.txt", &[b'a'; 2049]),
        upload("more.txt", &[b'a'; 3000]),
        // Over the request's limit: answered before it is read as JSON.
        raw("huge.txt", &"A".repeat(80_000)),
        "x".repeat(80_000),
    ];
    let theirs = bun(
        STAGE_TS,
        &json!({ "root": other.0.join("a"), "managed": managed, "bodies": bodies }),
    );
    for (i, body) in bodies.iter().enumerate() {
        let ours = front.json("POST", "/api/attachments", body).await;
        assert_eq!(
            plain(&ours, &front.root()),
            plain(&theirs["answers"][i], &other.0.join("a")),
            "{i}"
        );
    }
    // The same with a body of no declared length.
    let addr = front.addr;
    let chunk = "A".repeat(80_000);
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "POST /api/attachments HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {TOKEN}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{chunk}\r\n0\r\n\r\n",
            chunk.len()
        ))
        .await;
    assert_eq!(
        (
            status,
            serde_json::from_slice::<Value>(&body).expect("JSON")["error"].clone()
        ),
        (200, json!("That request is over the 67 KB limit."))
    );
}

#[tokio::test]
async fn turned_off_by_the_policy_nothing_is_taken() {
    let managed = json!({ "security": { "attachments": { "enabled": false } } });
    let front = Front::start(Some(&managed), None).await;
    let off = "File attachments are turned off by your organization's policy.";
    let refused = json!({ "ok": false, "error": off, "data": { "ok": false, "error": off } });
    for path in ["/api/attachments", "/api/attachments/describe"] {
        for body in ["", "{", &upload("a.txt", b"a")] {
            assert_eq!(front.json("POST", path, body).await, refused, "{path}");
        }
    }
    assert_eq!(
        front.json("GET", "/api/attachments/policy", "").await["data"]["enabled"],
        false
    );
    assert!(!front.root().exists());
}

#[tokio::test]
async fn every_route_needs_the_ui_token() {
    let front = Front::start(None, None).await;
    for (method, path) in [
        ("GET", "/api/attachments/policy"),
        ("POST", "/api/attachments"),
        ("POST", "/api/attachments/remove"),
        ("POST", "/api/attachments/describe"),
    ] {
        for token in ["", "agent-token", INTERNAL] {
            let (status, body) = front.send(method, path, token, "{}").await;
            assert_eq!(
                (status, &*body),
                (403, &b"forbidden"[..]),
                "{method} {path}"
            );
        }
    }
    assert!(!front.root().exists());
}

/// Makes the same planted folders under `root`, links among them.
fn plant(root: &Path, outside: &Path) {
    let dir = |at: &str| {
        let dir = root.join(at);
        std::fs::create_dir_all(&dir).expect("made");
        dir
    };
    let record = |at: &str, meta: &str| {
        std::fs::write(dir(at).join("meta.json"), meta).expect("written");
    };
    let good = |id: &str, extra: Value| {
        let mut meta = json!({ "id": id, "name": "a.txt", "bytes": 1, "chars": 1, "createdAt": "2000-01-01T00:00:00.000Z" });
        for (k, v) in extra.as_object().expect("an object") {
            meta[k] = v.clone();
        }
        meta.to_string()
    };
    for (id, extra) in [
        (
            "whole",
            json!({ "pages": 2, "hiddenRemoved": 3, "sourcePath": " s ", "kind": "image", "label": "forged" }),
        ),
        ("no-copy", json!({})),
        ("linked-copy", json!({})),
        ("other-id", json!({ "id": "else" })),
        ("bad-name", json!({ "name": ".." })),
        ("bad-bytes", json!({ "bytes": -1 })),
        ("bad-chars", json!({ "chars": 1.5 })),
        (
            "odd-extras",
            json!({ "pages": -1, "hiddenRemoved": 0, "sourcePath": 4 }),
        ),
        ("reserved", json!({ "name": "text.txt" })),
        ("many-chars", json!({ "chars": 50000 })),
    ] {
        let at = format!("2001-01-01/{id}");
        record(&at, &good(id, extra));
        std::fs::write(dir(&at).join("a.txt"), "x").expect("written");
    }
    std::fs::write(dir("2001-01-01/reserved").join("file-text.txt"), "x").expect("written");
    std::fs::remove_file(root.join("2001-01-01/no-copy/a.txt")).expect("removed");
    std::fs::remove_file(root.join("2001-01-01/linked-copy/a.txt")).expect("removed");
    std::fs::write(outside.join("secret"), "kept").expect("written");
    std::os::unix::fs::symlink(
        outside.join("secret"),
        root.join("2001-01-01/linked-copy/a.txt"),
    )
    .expect("linked");
    std::os::unix::fs::symlink(outside, root.join("2001-01-01/linked-folder")).expect("linked");
    std::os::unix::fs::symlink(outside, root.join("2002-02-02")).expect("linked");
    record(
        "2001-01-02/new",
        &good("new", json!({ "createdAt": "2999-01-01T00:00:00Z" })),
    );
    record("2001-01-02/damaged", "{");
    dir("2001-01-03/no-record");
    dir("2001-01-03/old-no-record");
    let old = SystemTime::UNIX_EPOCH + Duration::from_hours(262_968);
    std::fs::File::open(root.join("2001-01-03/old-no-record"))
        .and_then(|f| f.set_modified(old))
        .expect("dated");
    record("2001-01-04/Not-Ours", &good("Not-Ours", json!({})));
    record("2001-01-05/only", &good("only", json!({})));
    dir("2001-01-06");
    record("not-a-day/old", &good("old", json!({})));
    std::fs::write(root.join("2001-01-01/a-file"), "x").expect("written");
}

#[tokio::test]
async fn planted_folders_are_read_and_swept_as_typescript_does() {
    let front = Front::start(None, None).await;
    let (other, outside) = (Folder::new(), Folder::new());
    let theirs = other.0.join("attachments");
    std::fs::create_dir_all(front.root()).expect("made");
    std::fs::create_dir_all(&theirs).expect("made");
    plant(&front.root(), &outside.0);
    plant(&theirs, &outside.0);
    let ids = [
        "whole",
        "no-copy",
        "linked-copy",
        "other-id",
        "bad-name",
        "bad-bytes",
        "bad-chars",
        "odd-extras",
        "reserved",
        "many-chars",
        "linked-folder",
        "secret",
        "old",
        "Not-Ours",
    ];
    let read = bun(
        READ_TS,
        &json!({ "asks": [{ "root": front.root(), "ids": ids }] }),
    );
    let described = front
        .json(
            "POST",
            "/api/attachments/describe",
            &json!({ "ids": ids }).to_string(),
        )
        .await;
    assert_eq!(
        described["data"]["attachments"],
        read[0]["described"]["attachments"]
    );
    assert_eq!(
        described["data"]["missing"],
        read[0]["described"]["missing"]
    );
    assert_eq!(
        described["data"]["attachments"].as_array().map(Vec::len),
        Some(4)
    );

    let now = 1_767_225_600_000_i64;
    let swept = bun(SWEEP_TS, &json!({ "root": theirs, "now": now, "days": 7 }));
    assert_eq!(swept["removed"], front.group.sweep(now, 7));
    assert_eq!(tree(&front.root()), tree(&theirs));
    assert!(outside.0.join("secret").exists());
    let left = tree(&front.root());
    assert!(
        left.contains_key("2001-01-02/new") && !left.contains_key("2001-01-05"),
        "{left:?}"
    );
}

#[tokio::test]
async fn a_root_that_is_a_link_is_not_written_to() {
    let front = Front::start(None, None).await;
    let outside = Folder::new();
    std::fs::create_dir_all(front.home.join(".omp")).expect("made");
    std::os::unix::fs::symlink(&outside.0, front.root()).expect("linked");
    let answer = front
        .json("POST", "/api/attachments", &upload("a.txt", b"a"))
        .await;
    assert_eq!(
        answer["error"],
        "The attachments folder is a link, so nothing was written to it."
    );
    assert!(tree(&outside.0).values().all(|v| v == "dir"));
    assert_eq!(front.group.sweep(i64::MAX / 2, 1), 0);
}

#[tokio::test]
async fn the_sweep_runs_only_while_the_group_is_owned_here() {
    let front = Front::start(None, None).await;
    let old = front.root().join("2001-01-01").join("att-old");
    std::fs::create_dir_all(&old).expect("made");
    std::fs::write(
        old.join("meta.json"),
        r#"{"createdAt":"2001-01-01T00:00:00Z"}"#,
    )
    .expect("written");
    let table = |owner: &str| {
        OwnerTable::embedded()
            .with_owners(&json!({ "attachments": owner }).to_string())
            .expect("a table")
    };
    let (served, watched) = watch::channel(table("typescript"));
    let (switch, _) = OwnerSwitch::new(&front.folder.0, watched.clone());
    let every = Duration::from_millis(20);
    let task = tokio::spawn(Arc::clone(&front.group).sweep_when_owned(
        watched,
        switch.guards(),
        every,
        every,
    ));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(old.exists());
    served.send(table("rust")).expect("watched");
    common::soon("the sweep", async {
        while old.exists() {
            tokio::time::sleep(every).await;
        }
    })
    .await;
    task.abort();
}
