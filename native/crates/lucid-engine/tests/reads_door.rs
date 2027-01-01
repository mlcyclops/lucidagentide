// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The groups `design-doc`, `kgw-reads` and `creator-reads` behind the front door, beside the TypeScript modules their
//! routes of `desktop/dev.ts` are made of, run by bun over the same files.

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::{Conn, Door, Folder, SmallEngine, bun_at, door_with, up};
use lucid_engine::creator_reads::CreatorReads;
use lucid_engine::design_doc::DesignDoc;
use lucid_engine::kgw_reads::KgwReads;
use lucid_engine::local::Local;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// An engine that answers everything, so that a request that reaches it shows.
async fn engine() -> SmallEngine {
    SmallEngine::start(|mut c| async move {
        while let Some(head) = c.head().await {
            let _ = c.body(&head).await;
            c.send(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nengine")
                .await;
        }
    })
    .await
}

async fn front(engine: &SmallEngine, group: Arc<dyn Local>) -> Door {
    door_with(
        up(engine.addr),
        OwnerTable::embedded(),
        Limits::default(),
        |door| door.with_locals(TOKEN.to_owned(), vec![group]),
    )
    .await
}

async fn send(door: &Door, method: &str, target: &str, token: &str) -> (u16, Vec<u8>) {
    let addr = door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "{method} {target} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: 0\r\n\r\n"
        ))
        .await;
    (status, body)
}

async fn get(door: &Door, target: &str) -> Value {
    let (status, body) = send(door, "GET", target, TOKEN).await;
    assert_eq!(status, 200, "{target}");
    serde_json::from_slice(&body).expect("JSON")
}

/// The handler of `/api/design`.
const DESIGN: &str = r#"
const { existsSync, readFileSync } = await import("node:fs");
const d = await import("./desktop/design_doc.ts");
const { workspace } = await Bun.stdin.json();
const dp = d.designDocPath(workspace);
const exists = existsSync(dp);
let content = "";
if (exists) { try { content = readFileSync(dp, "utf8"); } catch {} }
console.log(JSON.stringify({ ok: true, data: { exists, path: dp, name: d.DESIGN_DOC_NAME, content } }));
"#;

#[tokio::test]
async fn the_design_document_is_read_as_typescript_reads_it() {
    let home = Folder::new();
    let workspace = home.0.join("wörk");
    std::fs::create_dir(&workspace).expect("a folder");
    let settings = home.0.join("lucid-gui.json");
    std::fs::write(&settings, json!({ "workspace": workspace }).to_string()).expect("written");
    let engine = engine().await;
    let group = Arc::new(DesignDoc::new(&home.0, &home.0, settings));
    let door = front(&engine, group).await;
    let file = workspace.join("DESIGN.md");
    let same = async |what: &str| {
        let theirs = bun_at(&home.0, DESIGN, &json!({ "workspace": workspace }));
        assert_eq!(get(&door, "/api/design").await, theirs, "{what}");
    };

    same("no file").await;
    std::fs::write(&file, b"\xef\xbb\xbf# Design\r\n\xc3\xa9 \xff end\n").expect("written");
    same("a file with a mark and a byte that is no text").await;
    std::fs::remove_file(&file).expect("removed");
    std::fs::create_dir(&file).expect("a folder");
    same("a folder of that name").await;

    assert_eq!(send(&door, "GET", "/api/design", "no").await.0, 403);
    assert_eq!(engine.accepted(), 0, "nothing reached the engine");
}

/// Stores the assets through the module that owns them, takes the file of one away, and lists them.
const ASSETS: &str = r#"
const { rmSync } = await import("node:fs");
const { join } = await import("node:path");
const a = await import("./desktop/kgw_assets.ts");
const png = (n) => new Uint8Array([0x89, 0x50, 0x4e, 0x47, 13, 10, 26, 10, n, 0, 0, 0, 0]);
const wav = new Uint8Array(Buffer.from("RIFF\0\0\0\0WAVEfmt ", "latin1"));
const root = a.kgwAssetRoot();
const first = a.storeAsset({ kind: "image", name: "first", data: png(1), origin: "upload" }, root, () => 1000);
a.storeAsset({ kind: "audio", name: "söund", data: wav }, root, () => 2000);
const gone = a.storeAsset({ kind: "image", name: "gone", data: png(2) }, root, () => 3000);
if (!first.ok || !gone.ok) throw new Error("not stored");
rmSync(join(root, gone.asset.id));
const list = (kind) => ({ ok: true, data: { assets: a.listAssets(kind) } });
console.log(JSON.stringify([list(), list("image"), list("audio"), list()]));
"#;

#[tokio::test]
async fn the_assets_are_listed_as_typescript_lists_them() {
    let home = Folder::new();
    let engine = engine().await;
    let door = front(&engine, Arc::new(KgwReads::new(&home.0))).await;
    let empty = get(&door, "/api/kgw/assets").await;
    assert_eq!(empty, json!({ "ok": true, "data": { "assets": [] } }));

    let theirs = bun_at(&home.0, ASSETS, &json!({}));
    let targets = [
        "/api/kgw/assets",
        "/api/kgw/assets?kind=image",
        "/api/kgw/assets?kind=audio",
        "/api/kgw/assets?kind=video",
    ];
    for (at, target) in targets.into_iter().enumerate() {
        assert_eq!(get(&door, target).await, theirs[at], "{target}");
    }
    assert_eq!(
        theirs[0]["data"]["assets"]
            .as_array()
            .expect("a list")
            .len(),
        2
    );
    assert_eq!(send(&door, "GET", "/api/kgw/assets", "no").await.0, 403);
    assert_eq!(engine.accepted(), 0, "nothing reached the engine");
}

/// Makes the ledgers with the modules that write them, a torn line at the end of each, and answers the reading
/// routes as `desktop/dev.ts` does.
const CREATOR: &str = r#"
const fs = await import("node:fs");
const { join, dirname } = await import("node:path");
const lib = await import("./desktop/creator_library.ts");
const jobs = await import("./desktop/creator_jobs.ts");
const img = await import("./desktop/creator_image.ts");
const mix = await import("./desktop/creator_mixer.ts");
const { base } = await Bun.stdin.json();
let at = 1000, n = 0;
const append = (path, line) => { fs.mkdirSync(dirname(path), { recursive: true }); fs.appendFileSync(path, line + "\n"); };
const io = {
  ensureDir: (dir) => fs.mkdirSync(dir, { recursive: true }),
  readText: (path) => { try { return fs.readFileSync(path, "utf8"); } catch { return ""; } },
  appendLine: append,
  copyIn: (src, dest) => { fs.mkdirSync(dirname(dest), { recursive: true }); fs.copyFileSync(src, dest); return fs.statSync(dest).size; },
  readBase64: (path) => fs.readFileSync(path).toString("base64"),
  removeFile: (path) => fs.rmSync(path, { force: true }),
  exists: (path) => fs.existsSync(path),
  writeBytes: (path, bytes) => { fs.mkdirSync(dirname(path), { recursive: true }); fs.writeFileSync(path, bytes); },
  writeText: (path, text) => { fs.mkdirSync(dirname(path), { recursive: true }); fs.writeFileSync(path, text); },
  now: () => (at += 10),
  id: () => "id_" + ++n,
};
const wav = Buffer.alloc(44 + 16000);
wav.write("RIFF", 0); wav.writeUInt32LE(36 + 16000, 4); wav.write("WAVEfmt ", 8); wav.writeUInt32LE(16, 16);
wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22); wav.writeUInt32LE(8000, 24); wav.writeUInt32LE(16000, 28);
wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34); wav.write("data", 36); wav.writeUInt32LE(16000, 40);
fs.mkdirSync(base, { recursive: true });
const picked = join(base, "picked.wav");
const other = join(base, "picked.mp3");
fs.writeFileSync(picked, wav);
fs.writeFileSync(other, "ID3 not much");
const one = lib.addTrack(io, base, { sourcePath: picked, title: "Öne", origin: "suno", prompt: "p", tags: ["A", "a", "b"] }).track;
lib.updateTrack(io, base, one.id, { rating: 4, review: "good" });
lib.addTrack(io, base, { sourcePath: other, parentId: one.id, kind: "remix" });
const gone = lib.addTrack(io, base, { sourcePath: picked, title: "gone" }).track;
fs.rmSync(join(lib.libraryAudioDir(base), gone.file));

const done = jobs.createJob(io, base, { kind: "probe", label: "probe x", provider: "x" });
jobs.startJob(io, base, done.id, { ok: true, cpuPct: 12.5, memPct: 40, gpuPct: null, vramPct: null, gpuEvidenceMissing: true, reason: "fine" });
jobs.recordJobArtifact(io, base, done.id, "art");
jobs.finishJob(io, base, done.id, "done");
const running = jobs.createJob(io, base, { kind: "image", label: "running" });
jobs.startJob(io, base, running.id);
jobs.requestJobCancel(io, base, running.id);
jobs.createJob(io, base, { kind: "image", label: "refused", admission: { ok: false, cpuPct: 99, memPct: 1, gpuPct: 1, vramPct: 1, gpuEvidenceMissing: false, reason: "busy" } });

const stored = img.storeArtifact(io, base, { kind: "image", bytes: new Uint8Array([1, 2, 3]), mime: "image/png", width: 2, height: 3, source: "local", prompt: "q", sidecars: { json: "{}" } }).artifact;
const lost = img.storeArtifact(io, base, { kind: "image", bytes: new Uint8Array([4]), mime: "image/png", width: 1, height: 1, source: "local" }).artifact;
fs.rmSync(join(img.artifactDir(base), lost.file));
for (const ledger of [lib.libraryLedger(base), jobs.jobsLedger(base), img.artifactLedger(base)]) fs.appendFileSync(ledger, '{"op":"add","tr');

const artifacts = () => img.foldArtifacts(io.readText(img.artifactLedger(base)));
const out = {};
out["/api/creator/artifacts"] = { ok: true, data: { artifacts: artifacts() } };
out["/api/creator/artifacts?id=" + stored.id] = { ok: true, data: { artifact: artifacts().find((a) => a.id === stored.id), dataUrl: "data:image/png;base64,AQID" } };
out["/api/creator/artifacts?id=" + lost.id] = { ok: false, error: "That artifact's file is missing." };
out["/api/creator/artifacts?id=none"] = { ok: false, error: "That artifact is not in the library." };
const tracks = lib.foldLibrary(io.readText(lib.libraryLedger(base)));
out["/api/creator/library"] = { ok: true, data: { tracks, stats: lib.libraryStats(tracks) } };
for (const id of [one.id, gone.id, "none", ""]) {
  const r = lib.trackAudio(io, base, id);
  out["/api/creator/track?id=" + id] = { ok: r.ok, error: r.error, data: r.ok ? { audioB64: r.audioB64, mime: r.mime, title: r.title } : null };
}
const m = mix.mixerTracks(io, base);
out["/api/creator/mixer/tracks"] = { ok: m.ok, error: m.error, data: m.ok ? { tracks: m.tracks, sampleRate: m.sampleRate, channels: m.channels } : null };
const list = jobs.listJobs(io, base);
out["/api/creator/jobs"] = { ok: true, data: { jobs: list, stats: jobs.jobStats(list) } };
console.log(JSON.stringify(out));
"#;

fn creator(home: &Folder, flavor: &str) -> Arc<CreatorReads> {
    let env = HashMap::from([("LUCID_BUILD_FLAVOR".to_owned(), flavor.to_owned())]);
    Arc::new(CreatorReads::new(&home.0, &home.0, &env))
}

#[tokio::test]
async fn the_creator_ledgers_are_answered_as_typescript_answers_them() {
    let home = Folder::new();
    let base = home.0.join(".omp").join("creator");
    let theirs = bun_at(&home.0, CREATOR, &json!({ "base": base }));
    let engine = engine().await;
    let door = front(&engine, creator(&home, "creator")).await;
    let theirs = theirs.as_object().expect("targets");
    assert_eq!(theirs.len(), 11);
    for (target, want) in theirs {
        assert_eq!(&get(&door, target).await, want, "{target}");
    }
    assert_eq!(engine.accepted(), 0, "nothing reached the engine");

    // The writes are lent.
    for target in ["/api/creator/jobs", "/api/creator/library"] {
        assert_eq!(send(&door, "POST", target, "no").await.0, 403);
        assert_eq!(
            send(&door, "POST", target, TOKEN).await,
            (200, b"engine".to_vec()),
            "{target}"
        );
    }
}

#[tokio::test]
async fn another_build_refuses_the_creator_routes_in_the_words_of_typescript() {
    let home = Folder::new();
    let engine = engine().await;
    let door = front(&engine, creator(&home, "agent")).await;
    let source = std::fs::read_to_string(common::repo().join("desktop").join("dev.ts"))
        .expect("the engine's source");
    for route in ["artifacts", "jobs", "library", "mixer/tracks", "track"] {
        let answer = get(&door, &format!("/api/creator/{route}")).await;
        assert_eq!(answer["ok"], json!(false), "{route}");
        let error = answer["error"].as_str().expect("why");
        assert!(source.contains(&format!("error: \"{error}\"")), "{error}");
    }
    assert_eq!(engine.accepted(), 0, "nothing reached the engine");
}
