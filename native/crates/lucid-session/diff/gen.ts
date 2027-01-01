// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential fixture generator: runs the original desktop/*.ts modules and records inputs and outputs.
// Regenerate from the repo root: bun native/crates/lucid-session/diff/gen.ts
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..", "..", "..", "..");
const d = (m: string) => join(root, "desktop", m);

// chat_bg reads homedir() at import time and Bun caches it at startup, so re-exec with HOME pointed at a scratch dir.
const scratch = process.env.LUCID_GEN_SCRATCH ?? mkdtempSync(join(tmpdir(), "lucid-session-gen-"));
if (!process.env.LUCID_GEN_SCRATCH) {
  const r = Bun.spawnSync([process.execPath, fileURLToPath(import.meta.url)], { env: { ...process.env, HOME: scratch, USERPROFILE: scratch, LUCID_GEN_SCRATCH: scratch }, stdout: "inherit", stderr: "inherit" });
  rmSync(scratch, { recursive: true, force: true });
  process.exit(r.exitCode ?? 1);
}
if (!(await import("node:os")).homedir().startsWith(scratch)) throw new Error("homedir() is not the scratch dir; refusing to touch the real home");

const ailocRead = await import(d("ailoc_read.ts"));
const ailocLog = await import(d("ailoc_log.ts"));
const chatBg = await import(d("chat_bg.ts"));
const { ndjsonStream } = await import(d("chat_stream.ts"));
const { buildUserTurnPreamble } = await import(d("preamble.ts"));
const owner = await import(d("session_owner.ts"));
const steps = await import(d("session_steps.ts"));
const sub = await import(d("subagent_activity.ts"));
const { toolCode } = await import(d("tool_code.ts"));
const fail = await import(d("tool_failure.ts"));
const { toolInput, toolIntent } = await import(d("tool_input.ts"));
const pend = await import(d("turn_pending.ts"));
const { LiveTurn } = await import(d("turn_recovery.ts"));
const ij = await import(d("interject_store.ts"));
const { HEALTH_PROBE_NOTE } = await import(d("health_watch.ts"));

type Case = { in: unknown; out: unknown };
const fx: Record<string, Case[]> = {};
const add = (name: string, input: unknown, out: unknown) => { (fx[name] ??= []).push({ in: input, out: out === undefined ? null : out }); };
const tmp = (tag: string) => mkdtempSync(join(scratch, `${tag}-`));
const line = (o: unknown) => JSON.stringify(o);

// ---------- ailoc_read ----------
const S = (o: Record<string, unknown>) => line({ id: "a", ts: 1, model: "m", identity: "i", identitySource: "s", repo: "r", filePath: null, tool: "edit", added: 1, removed: 0, ...o });
const ledgers: (string | null)[] = [
  null, "", "\n\n", "{torn\n", S({}) + "\n", S({}) + "\n" + S({ model: "n", added: 5 }) + "\n{half",
  "[1]\nnull\n42\n\"s\"\n" + S({ model: "x" }), line({ model: "only" }), line({ model: "m", ts: "7", added: "4", removed: "2", repo: 9, filePath: 5, sessionId: "" }),
  line({ model: 3 }) + "\n" + line({ model: "ok", sessionId: "S9", filePath: "a/b.ts" }), S({ model: "é日本", repo: "r\u00e9", identity: "zoë" }) + "\n" + S({ identity: "amy" }),
  "  \n" + S({ added: 2, removed: 3 }) + "\r\n" + S({ added: 4 }) + "\r\n",
  Array.from({ length: 60 }, (_, i) => S({ model: `m${i % 7}`, repo: `r${i}`, added: i, removed: i % 3 })).join("\n"),
  S({ model: "a", added: 3 }) + "\n" + S({ model: "b", added: 3 }) + "\n" + S({ model: "c", added: 3 }),
];
for (const text of ledgers) {
  const dir = tmp("lg");
  const p = join(dir, "l.jsonl");
  if (text !== null) writeFileSync(p, text);
  const samples = ailocRead.readAiLocSamples(p);
  add("read_ailoc_samples", { text }, samples);
  add("aggregate_ailoc", { samples, now: "2026-07-13T00:00:00Z" }, ailocRead.aggregateAiLoc(samples, "2026-07-13T00:00:00Z"));
}

// ---------- ailoc_log ----------
const uris = ["xd://a", "local://x", "agent://1", "skill://s", "artifact://x", "proc://1", "mcp://r", "file:///w/a.ts", "FILE://x", "https://e.com", "HTTP://x", "src/app.ts", "/w/a.ts", "C:\\w\\a.ts", "", "1abc://x", "://x", "a+b.c-d://x", "a:/x", "Xd://CASE", "ssh://host/p", "data:text/plain,x"];
for (const u of uris) add("is_internal_uri", { uri: u }, ailocLog.isInternalUri(u));
const caps: Record<string, unknown>[] = [
  { model: "m", identity: "i", identitySource: "email", repo: "r", tool: "edit", added: 7, removed: 3 },
  { model: "m", identity: "i", identitySource: "email", repo: "r", tool: "edit", added: 0, removed: 0 },
  { model: "", identity: "", identitySource: "", repo: "", tool: "", added: 1, removed: 0 },
  { model: "m", identity: "i", identitySource: "e", repo: "r", tool: "write", added: -1, removed: 0 },
  { model: "m", identity: "i", identitySource: "e", repo: "r", tool: "write", added: 0.5, removed: 0 },
  { model: "m", identity: "i", identitySource: "e", repo: "r", tool: "write", added: 1, removed: 1.5 },
  { model: "m", identity: "i", identitySource: "e", repo: "r", tool: "write", added: 9007199254740991, removed: 0 },
  { model: "m", identity: "i", identitySource: "e", repo: "r", tool: "edit", filePath: "xd://knowledge_search", added: 1, removed: 0 },
  { model: "m", identity: "i", identitySource: "e", repo: "r", tool: "edit", filePath: "/w/a.ts", added: 1, removed: 0, sessionId: "S1" },
  { model: "é", identity: "日本", identitySource: "e", repo: "r", tool: "edit", filePath: "file:///w/é.ts", added: 2, removed: 2, sessionId: "" },
  { model: "m", identity: "i", identitySource: "e", repo: "r", tool: "edit", filePath: "", added: 0, removed: 4 },
];
for (const c of caps) {
  const dir = tmp("rec");
  const p = join(dir, "sub", "l.jsonl");
  const s = ailocLog.recordAiLoc(c, { logPath: p });
  const strip = (o: Record<string, unknown> | null) => { if (!o) return o; const { id: _i, ts: _t, ...r } = o; return r; };
  const file = existsSync(p) ? readFileSync(p, "utf8").split("\n").filter(Boolean).map((l) => strip(JSON.parse(l))) : [];
  add("record_ailoc", { capture: c }, { sample: strip(s), file });
}

// ---------- chat_bg ----------
const bgFile = join(scratch, ".omp", "lucid-chatbg.json");
const bgCases: { file: string | null; patches: Record<string, unknown>[] }[] = [
  { file: null, patches: [] }, { file: "{torn", patches: [] }, { file: line({ image: "i", mode: "ambient", opacity: 0.5 }), patches: [] },
  { file: line({ image: 5, mode: "flashlight", opacity: "x" }), patches: [] }, { file: line({ image: "i", mode: "bogus", opacity: 2 }), patches: [] },
  { file: line({ image: "i", mode: "flashlight", opacity: 1 }), patches: [] }, { file: line({ image: "i", opacity: 0 }), patches: [] }, { file: "[]", patches: [] },
  { file: null, patches: [{ image: "data:x", mode: "ambient", opacity: 0.5 }] },
  { file: null, patches: [{ mode: "flashlight" }] },
  { file: null, patches: [{ image: "a" }, { mode: "flashlight" }, { opacity: 0.9 }, { image: "" }] },
  { file: null, patches: [{ image: "a", mode: "sparkle", opacity: 7 }] },
  { file: null, patches: [{ image: "a", opacity: 0 }, { opacity: -1 }, { opacity: 1 }] },
  { file: null, patches: [{ image: "é日", mode: "ambient" }, { mode: "off" }] },
  { file: line({ image: "keep", mode: "ambient", opacity: 0.7 }), patches: [{ opacity: 0.3 }] },
  { file: null, patches: [{ image: "x".repeat(12 * 1024 * 1024 + 1) }] },
  { file: "", patches: [] }, { file: line({ image: "i", mode: "ambient" }), patches: [] }, { file: line({ image: "é日", mode: "flashlight", opacity: 0.1 }), patches: [] },
  { file: null, patches: [{ image: "a", mode: "ambient" }, { image: "b" }] }, { file: line({ image: "z", mode: "ambient", opacity: 0.4 }), patches: [{ image: "" }] }, { file: null, patches: [{ opacity: 0.5 }, { mode: "flashlight", image: "q" }] },
];
for (const c of bgCases) {
  rmSync(bgFile, { force: true });
  if (c.file !== null) { mkdirSync(dirname(bgFile), { recursive: true }); writeFileSync(bgFile, c.file); }
  const loaded = chatBg.loadChatBg();
  const results = c.patches.map((p) => { const r = chatBg.saveChatBg(p); return r; });
  const fileAfter = c.patches.length && existsSync(bgFile) ? JSON.parse(readFileSync(bgFile, "utf8")) : null;
  const inPatches = c.patches.map((p) => (typeof p.image === "string" && p.image.length > 1000 ? { ...p, image: { repeat: ["x", p.image.length] } } : p));
  if (c.patches.length === 0) add("load_chat_bg", { file: c.file }, loaded);
  else add("save_chat_bg", { file: c.file, patches: inPatches }, { results, fileAfter });
}

// ---------- chat_stream (framing + failure path; Response/AbortSignal are not portable) ----------
const streamCases: { events: unknown[]; throws: boolean }[] = [
  { events: [], throws: false }, { events: [{ type: "done" }], throws: false }, { events: [{ type: "token", text: "hi" }, { type: "done" }], throws: false },
  { events: [{ type: "token", text: "é日本\u{1F600}\n\t\"q\"\\" }], throws: false }, { events: [{ type: "x", n: 1, nested: { a: [1, 2, { b: null }] } }], throws: false },
  { events: [{ type: "token", text: "partial" }], throws: true }, { events: [], throws: true }, { events: [{ b: 1, a: 2, type: "k" }], throws: false },
  { events: [{ type: "t", text: "\u0001\u001f\u007f" }], throws: false }, { events: [{ type: "t" }, { type: "t" }, { type: "t" }], throws: true },
  { events: ["str", 5, true, null, [1]], throws: false }, { events: [{ type: "u", text: "\u2028\u2029" }], throws: false },
];
for (const c of streamCases) {
  const res = ndjsonStream("diff", async (emit: (e: unknown) => void) => { for (const e of c.events) emit(e); if (c.throws) throw new Error("secret"); });
  add("ndjson_stream", c, await res.text());
}

// ---------- preamble ----------
const pre = (o: Record<string, unknown>) => ({ persona: null, skill: null, profile: "", memoryRecall: null, memoryRecallDelivered: false, ...o });
for (const st of [
  pre({}), pre({ persona: "P" }), pre({ skill: "K", profile: "F" }), pre({ designInvariants: "D" }), pre({ creatorMode: "C" }), pre({ spokenReply: "S" }),
  pre({ memoryRecall: "M" }), pre({ memoryRecall: "M", memoryRecallDelivered: true }), pre({ persona: "", skill: "", memoryRecall: "" }),
  pre({ persona: "P", skill: "K", profile: "F", designInvariants: "D", creatorMode: "C", spokenReply: "S", memoryRecall: "M" }),
  pre({ persona: "é日本\n", profile: "\u{1F600}" }), pre({ spokenReply: null, creatorMode: null, designInvariants: "" }),
]) add("build_user_turn_preamble", st, buildUserTurnPreamble(st));

// ---------- session_owner ----------
for (const s of ["starting", "working", "needs-approval", "awaiting-input", "done", "stopped", "error", "", "Stopped", "ERROR"]) add("lane_holds_session", { status: s }, owner.laneHoldsSession(s));
const L = (id: string, sid: string | null, status: string) => ({ id, name: `n-${id}`, sessionId: sid, status });
const mains = [{ sessionId: "M", busy: false }, { sessionId: "M", busy: true }, { sessionId: null, busy: false }];
const laneSets = [[], [L("L1", "M", "working")], [L("L1", "M", "stopped")], [L("L1", "X", "error")], [L("L1", null, "starting")], [L("A", "X", "stopped"), L("B", "X", "working"), L("C", "X", "done")], [L("L1", "S", "needs-approval")]];
for (const main of mains) for (const lanes of laneSets) for (const id of ["M", "X"]) add("session_live", { id, main, lanes }, owner.sessionLive(id, main, lanes));
for (const main of mains) for (const lanes of laneSets.slice(0, 7)) {
  const rows = [{ id: "M", title: "a" }, { id: "S", title: "b" }, { id: "Z", title: "c" }];
  add("with_live_state", { rows, main, lanes }, owner.withLiveState(rows, main, lanes));
}

// ---------- session_steps ----------
const T = (k: string, turn: unknown, extra: Record<string, unknown> = {}) => line({ k, turn, ...extra });
const foldCases: string[][] = [
  [], ["", "  ", "{oops", "42", "null", '"str"'],
  [T("prompt", 2), T("tool", 2, { name: "read", detail: "a.ts" }), T("prompt", 1), T("think", 1, { text: "hmm" }), T("prompt", 3)],
  [T("tool", 0, { name: "x" }), line({ k: "tool", name: "y" }), T("think", -1, { text: "z" }), T("tool", 1.5, { name: "f" }), T("tool", "x", { name: "s" })],
  [T("think", 1, { text: "x".repeat(20000) }), T("think", 1, { text: "overflow" })],
  [T("think", 1, { text: "x".repeat(19990) }), T("think", 1, { text: "y".repeat(50) }), T("think", 1, { text: "z" })],
  Array.from({ length: 450 }, (_, i) => T("tool", 1, { name: `t${i}`, detail: "" })),
  [T("fail", 1, { tool: "bash", reason: "r", command: "make", detail: "nf" }), T("fail", 1, { tool: "eval", reason: "r", command: "", detail: "" }), T("fail", 1, {})],
  [T("tool", 1, { name: "", detail: "d" }), T("tool", 1, { name: "n".repeat(900), detail: "é".repeat(900) }), T("fail", 1, { tool: "t".repeat(700), reason: "r".repeat(700), command: "c".repeat(700), detail: "d".repeat(5000) })],
  [T("think", 1, { text: "a", over: true }), T("think", 2, { text: "b", over: false }), T("think", 1, { text: 5 })],
  [T("fail", 1, { command: 5, detail: 6 }), T("tool", 1, { name: 5, detail: null })],
  [T("tool", 3, { name: "c" }), T("tool", 1, { name: "a" }), T("fail", 2, { tool: "b" }), T("tool", 1, { name: "a2" })],
  Array.from({ length: 300 }, (_, i) => (i % 2 ? T("tool", 1, { name: `t${i}` }) : T("fail", 1, { tool: `f${i}` }))).concat(Array.from({ length: 200 }, (_, i) => T("tool", 1, { name: `x${i}` }))),
];
for (const lines of foldCases) add("fold_steps", { lines }, steps.foldSteps(lines));

type Op = { op: string; sid?: string | null; e?: Record<string, unknown>; n?: number };
const tool = (name: string, detail = "") => ({ type: "tool", name, detail });
const think = (text: string) => ({ type: "thinking", text });
const blk = (o: Record<string, unknown>) => ({ type: "block", ...o });
const scen: Op[][] = [
  [{ op: "begin", sid: "s1" }, { op: "event", sid: "s1", e: think("planning ") }, { op: "event", sid: "s1", e: think("the fix") }, { op: "event", sid: "s1", e: tool("read", "app.ts") }, { op: "event", sid: "s1", e: blk({ tool: "bash", reason: "tool failed", command: "make", quarantined: false }) }, { op: "end", sid: "s1" }, { op: "read", sid: "s1" }],
  [{ op: "begin", sid: "s1" }, { op: "event", sid: "s1", e: blk({ tool: "write", reason: "hidden", quarantined: true }) }, { op: "event", sid: "s1", e: blk({ tool: "write", reason: "hidden" }) }, { op: "end", sid: "s1" }, { op: "read", sid: "s1" }],
  [{ op: "begin", sid: "s1" }, { op: "event", sid: "s1", e: { type: "token", text: "hello" } }, { op: "event", sid: "s1", e: { type: "usage" } }, { op: "end", sid: "s1" }, { op: "read", sid: "s1" }],
  [{ op: "begin", sid: "s1" }, { op: "event", sid: "s1", e: tool("a") }, { op: "reset" }, { op: "begin", sid: "s1" }, { op: "event", sid: "s1", e: tool("b") }, { op: "read", sid: "s1" }],
  [{ op: "begin", sid: "s1" }, { op: "sync", sid: "s1", n: 5 }, { op: "begin", sid: "s1" }, { op: "event", sid: "s1", e: tool("x") }, { op: "end", sid: "s1" }, { op: "read", sid: "s1" }, { op: "sync", sid: "s1", n: 2 }, { op: "begin", sid: "s1" }, { op: "event", sid: "s1", e: tool("y") }, { op: "read", sid: "s1" }],
  [{ op: "event", sid: "fresh", e: tool("x") }, { op: "read", sid: "fresh" }],
  [{ op: "begin", sid: "" }, { op: "begin", sid: null }, { op: "begin", sid: "../../evil" }, { op: "event", sid: "../../evil", e: tool("x") }, { op: "read", sid: ".." }, { op: "read", sid: "../../evil" }, { op: "read", sid: "______evil" }],
  [{ op: "begin", sid: "s1" }, { op: "event", sid: "s1", e: tool("a") }, { op: "end", sid: "s1" }, { op: "read", sid: "s1" }, { op: "delete", sid: "s1" }, { op: "read", sid: "s1" }],
  [{ op: "begin", sid: "a/b c" }, { op: "event", sid: "a/b c", e: tool("x", "d") }, { op: "read", sid: "a/b c" }, { op: "read", sid: "a_b_c" }],
  [{ op: "begin", sid: "s" }, { op: "event", sid: "s", e: think("first") }, { op: "begin", sid: "s" }, { op: "event", sid: "s", e: think("second") }, { op: "read", sid: "s" }],
  [{ op: "begin", sid: "s" }, { op: "event", sid: "s", e: think("y".repeat(19999)) }, { op: "event", sid: "s", e: think("zzzz") }, { op: "event", sid: "s", e: think("more") }, { op: "end", sid: "s" }, { op: "read", sid: "s" }],
  [{ op: "begin", sid: "s" }, ...Array.from({ length: 405 }, (_, i) => ({ op: "event", sid: "s", e: tool(`t${i}`) })), { op: "read", sid: "s" }],
  [{ op: "begin", sid: "s" }, { op: "sync", sid: "s", n: 3.9 }, { op: "sync", sid: "s", n: -4 }, { op: "sync", sid: "s", n: 0 / 0 }, { op: "begin", sid: "s" }, { op: "event", sid: "s", e: tool("x") }, { op: "read", sid: "s" }],
  [{ op: "begin", sid: "s" }, { op: "event", sid: "s", e: tool("n".repeat(900), "d".repeat(900)) }, { op: "event", sid: "s", e: blk({ tool: "b", reason: "r".repeat(900), command: "c".repeat(900), detail: "e".repeat(9000), quarantined: false }) }, { op: "read", sid: "s" }],
  [{ op: "begin", sid: "s" }, { op: "event", sid: "s", e: blk({ quarantined: false }) }, { op: "event", sid: "s", e: { type: "thinking" } }, { op: "read", sid: "s" }],
];
for (const ops of scen) {
  const dir = tmp("st");
  process.env.LUCID_STEPS_DIR = dir;
  steps._resetStepsForTest();
  const reads: unknown[] = [];
  for (const o of ops) {
    if (o.op === "begin") steps.beginStepTurn(o.sid);
    else if (o.op === "end") steps.endStepTurn(o.sid);
    else if (o.op === "sync") steps.syncStepTurns(o.sid, o.n);
    else if (o.op === "event") steps.noteStepEvent(o.sid, o.e);
    else if (o.op === "reset") steps._resetStepsForTest();
    else if (o.op === "delete") steps.deleteSteps(o.sid);
    else if (o.op === "read") reads.push(steps.readTurnSteps(o.sid));
  }
  add("step_recorder", { ops: ops.map((o) => (o.op === "sync" && Number.isNaN(o.n) ? { ...o, n: "NaN" } : o)) }, reads);
  delete process.env.LUCID_STEPS_DIR;
}

// ---------- subagent_activity ----------
const msg = (role: string, content: unknown) => line({ type: "message", id: "x", message: { role, content } });
const FIX = [
  line({ type: "session", version: 3, id: "c", timestamp: "2026-09-27T01:34:27.654Z" }), line({ type: "model_change", id: "m1", model: "anthropic/claude-haiku-4-5" }),
  msg("user", [{ type: "text", text: "Complete the assignment below, thoroughly:\n\n# Target\nBuild it." }]),
  msg("assistant", [{ type: "thinking", thinking: "I will read first." }, { type: "toolCall", id: "t1", name: "read", arguments: { path: "game.html:1-300", _i: "Sampling" } }]),
  msg("toolResult", [{ type: "text", text: "x" }]), msg("assistant", [{ type: "toolCall", id: "t2", name: "bash", arguments: { command: "ls *.html" } }]),
  msg("assistant", [{ type: "text", text: "Done: 9 holes." }]),
].join("\n");
const tr = (...ms: string[]) => ms.join("\n");
const transcripts: string[] = [
  "", FIX, `{torn\n${FIX}\nnot json`, tr(msg("assistant", [{ type: "toolCall", name: "yield", arguments: { data: { s: 1 } } }])),
  tr(msg("assistant", [{ type: "thinking", thinking: `The${"!".repeat(4095)}` }]), msg("assistant", [{ type: "text", text: "a row of ==== is fine" }])),
  tr(msg("assistant", [{ type: "thinking", thinking: `${"é".repeat(63)}${"é".repeat(64)}x` }])), tr(msg("assistant", [{ type: "text", text: "  spaced\n\t out  " + "z".repeat(400) }])),
  tr(msg("user", [{ type: "image" }, { type: "text", text: "Complete the assignment below, thoroughly: " + "w".repeat(500) }]), msg("user", [{ type: "text", text: "later" }])),
  tr(msg("assistant", [{ type: "toolCall", name: "m", arguments: { n: 1, z: "first string" } }]), msg("assistant", [{ type: "toolCall", name: "m", arguments: { n: 1 } }])),
  tr(msg("assistant", [{ type: "toolCall", name: "x".repeat(50), arguments: { command: "c".repeat(300) } }])),
  tr(...Array.from({ length: 20 }, (_, i) => msg("assistant", [{ type: "toolCall", name: "read", arguments: { _i: `step ${i}` } }]))),
  tr(msg("assistant", "not an array"), msg("tool", [{ type: "text", text: "x" }]), line({ type: "message" }), line({ type: "model_change", model: 5 })),
  tr(msg("assistant", [{ type: "thinking", thinking: "" }, { type: "text", text: "" }, { type: "toolCall", name: "bash", arguments: { i: "  ", command: "ls" } }])),
  tr(line({ type: "session", timestamp: "1970-01-01T00:00:01.500Z" }), line({ type: "session", timestamp: "nope" })),
];
for (const t of transcripts) {
  for (const max of [12, 3]) add("parse_subagent_transcript", { jsonl: t, max }, sub.parseSubagentTranscript(t, max));
  add("transcript_started_at", { jsonl: t }, sub.transcriptStartedAt(t));
}
for (const t of ["", line({ type: "session", timestamp: "2026-09-27T01:34:27.654Z" }), "{torn\n" + line({ type: "session", timestamp: "1970-01-01T00:00:01.500Z" }), line({ type: "session", timestamp: 5 }), line({ type: "message", x: "session" })]) add("transcript_started_at", { jsonl: t }, sub.transcriptStartedAt(t));
for (const f of ["C:/s/2026_id.jsonl", "C:/s/2026_id.JSONL", "C:/s/2026_id.txt", null, "", "a.jsonl", ".jsonl", "/x/y/z.jsonl.jsonl", "é/日.jsonl", "noext"]) add("subagent_artifacts_dir", { file: f }, sub.subagentArtifactsDir(f));

function mem(o: { files: Record<string, string>; list: string[]; dir: string; mtimeMd?: number; mtimeJsonl?: number; failRead?: string | null }): any {
  return {
    exists: (p: string) => p in o.files || p === o.dir,
    readText: (p: string) => { if (o.failRead && p.includes(o.failRead)) throw new Error("locked"); if (!(p in o.files)) throw new Error("ENOENT"); return o.files[p]!; },
    list: () => o.list, mtime: (p: string) => (p.endsWith(".md") ? o.mtimeMd ?? 1234 : o.mtimeJsonl ?? 1234), size: (p: string) => o.files[p]?.length ?? 0,
  };
}
const P = "C:/s/2026_parent";
type MemSpec = { files: Record<string, string>; list: string[]; dir: string; mtimeMd?: number; mtimeJsonl?: number; failRead?: string | null };
const base: MemSpec = { files: { [`${P}/AbyssalBreakout.jsonl`]: FIX, [`${P}/AbyssalBreakout.md`]: "# report", [`${P}/NeonRampage.jsonl`]: FIX, [`${P}/notes.txt`]: "ignored" }, list: ["AbyssalBreakout.jsonl", "AbyssalBreakout.md", "NeonRampage.jsonl", "notes.txt"], dir: P };
const memSpecs: [MemSpec, string | null][] = [
  [base, `${P}.jsonl`], [base, "C:/s/other.jsonl"], [base, null], [base, `${P}.txt`], [{ ...base, failRead: "Neon" }, `${P}.jsonl`],
  [{ ...base, mtimeMd: 9999, mtimeJsonl: 5555 }, `${P}.jsonl`], [{ ...base, list: [] }, `${P}.jsonl`], [{ ...base, list: ["b.jsonl", "a.jsonl", "c.md"], files: { [`${P}/a.jsonl`]: FIX, [`${P}/b.jsonl`]: "", [`${P}/b.md`]: "r" } }, `${P}.jsonl`],
  [{ ...base, list: ["only.md"], files: { [`${P}/only.md`]: "x" } }, `${P}.jsonl`], [{ ...base, list: ["é.jsonl"], files: { [`${P}/é.jsonl`]: FIX } }, `${P}.jsonl`], [{ ...base, mtimeJsonl: 100 }, `${P}.jsonl`],
];
for (const [spec, sf] of memSpecs) {
  add("list_subagent_runs", { spec, sessionFile: sf }, sub.listSubagentRuns(sf, mem(spec)));
  for (const since of [0, 1000, 2000]) add("subagent_pulse", { spec, sessionFile: sf, since }, sub.subagentPulse(sf, since, mem(spec)));
}
const resSpec: MemSpec = { ...base, files: { ...base.files, [`${P}/Long.md`]: "0123456789", [`${P}/é.md`]: "日本語テキスト" } };
for (const [name, max] of [["Long", 4], ["Long", 99], ["Long", 0], ["NeonRampage", 99], ["", 9], ["../x", 9], ["a/b", 9], ["a\\b", 9], ["..", 9], ["x..y", 9], ["é", 3], ["AbyssalBreakout", 4]] as [string, number][])
  add("read_subagent_result", { spec: resSpec, sessionFile: `${P}.jsonl`, name, max }, sub.readSubagentResult(`${P}.jsonl`, name, max, mem(resSpec)));
add("read_subagent_result", { spec: resSpec, sessionFile: null, name: "Long", max: 9 }, sub.readSubagentResult(null, "Long", 9, mem(resSpec)));

// ---------- tool_code ----------
const tcCases: Record<string, unknown>[] = [
  {}, { rawInput: "s" }, { rawInput: null, input: null }, { input: { path: "a", content: "x" } }, { rawInput: { file_path: "f.ts", content: "hi" } }, { rawInput: { content: "hi" } },
  { rawInput: { path: "a", content: "abcdef".repeat(11000) } }, { rawInput: { path: "a", old_string: "x", new_string: "y" } }, { rawInput: { path: "a", old_text: "x" } }, { rawInput: { path: "a", newText: "y" } },
  { rawInput: { path: "a", content: "c", old_text: "x", new_text: "y" } }, { rawInput: { path: "a", edits: [{ op: "create", diff: "l1\nl2\n" }] } },
  { rawInput: { path: "a", edits: [{ op: "update", diff: "@@\n-a\n+b" }, { op: "create", diff: "x\ny\n" }, { op: "update" }, 7, null] } },
  { rawInput: { path: "a", edits: [{ old_text: "a", new_text: "b" }, { oldText: "c", newText: "d" }] } }, { rawInput: { path: "a", edits: [{ op: "delete" }] } }, { rawInput: { path: "a", edits: [{ rename: "b" }] } },
  { rawInput: { path: "a", edits: [{ op: "noop" }] } }, { rawInput: { path: "a", edits: [] } }, { kind: "edit", rawInput: { path: "a", input: "zzz" } }, { title: "Edit a.ts", rawInput: { input: "zzz" } },
  { title: "credit", rawInput: { input: "zzz" } }, { kind: "other", rawInput: { input: "*** Begin Patch\n*** Update File: a\n*** End Patch\n" } }, { kind: "other", rawInput: { input: "*** Begin Patch\r\nx\n*** End Patch" } },
  { kind: "other", rawInput: { input: "*** Begin Patch\nno end" } }, { kind: "execute", rawInput: { command: "ls" } }, { rawInput: { path: "é/日.ts", content: "é日üb" } }, { rawInput: { path: 5, content: "c" } },
];
for (const u of tcCases) for (const cap of [65536, 3]) add("tool_code", { u, cap }, toolCode(u, (p: string) => `/w/${p}`, cap));

// ---------- tool_failure ----------
const tfCases: unknown[] = [
  {}, null, "str", { status: "failed" }, { status: "rejected" }, { status: "whatever" }, { content: [{ type: "text", text: "no such tool" }] }, { content: [{ type: "content", content: { type: "text", text: "ENOENT" } }] },
  { rawOutput: "boom" }, { rawOutput: { error: "exit code 1" } }, { message: "a\n\n  b\t c" }, { message: "x".repeat(500) }, { message: "y".repeat(5000) }, { rawOutput: "error: nf\r\nexit 127  " },
  { content: [{ type: "text", text: "line one" }], message: "line two" }, { reason: "r", error: "e", message: "m", rawOutput: "o", content: [{ text: "c" }] }, { content: [1, null, { text: 5 }, { text: "" }], rawOutput: { error: 3 }, message: 7 },
  { message: "é  日本\u3000語" }, { rawInput: { command: "make demo" }, title: "$ x" }, { rawInput: { script: "pip install" } }, { input: { code: "1 + 1" } }, { title: "$ grep -n x Makefile" },
  { title: "Opening game" }, { rawInput: { command: "x".repeat(900) } }, { status: "failed", content: [{ type: "text", text: "syntax error" }] }, { status: "rejected", message: "no such tool" }, { rawInput: { command: "  " }, title: "$   spaced  " },
  { rawInput: { cmd: "c", input: "i" } }, { rawInput: { input: " last " } }, { rawInput: "str", title: "$ t" }, { content: [{ text: "a  \r\n  b" }, { content: { text: "n" } }], rawOutput: "r\n\n\n" },
];
for (const u of tfCases) {
  add("tool_failure_message", u, fail.toolFailureMessage(u)); add("tool_failure_detail", u, fail.toolFailureDetail(u));
  add("tool_failure_command", u, fail.toolFailureCommand(u)); add("tool_failure_reason", u, fail.toolFailureReason(u));
}

// ---------- tool_input / tool_intent ----------
const tiCases: Record<string, unknown>[] = [
  { rawInput: { command: " bun test ", i: "R" } }, { rawInput: { pattern: "TODO", paths: ["src", "test"] } }, { rawInput: { pattern: "TODO", path: "src" } }, { rawInput: { path: "a.ts", content: "x".repeat(100) } },
  { rawInput: { content: "x", edits: [{ old_text: "a" }] } }, { input: "  x  " }, { rawInput: "y".repeat(5000) }, { rawInput: "   " }, { rawInput: { command: "  ", cmd: "b", query: "q" } }, { rawInput: { url: "http://x", expression: "1" } },
  { rawInput: { a: null, b: "", c: 1, oldText: "x" } }, { rawInput: { pattern: "p", paths: ["a", 3, "b"] } }, { rawInput: { command: "é".repeat(5000) } }, {}, { rawInput: null }, { rawInput: 5 },
  { rawInput: { x: { y: [1, 2] }, z: "é日" } }, { rawInput: { n: 10 } }, { rawInput: { i: "  Reading  ", command: "ls" } }, { rawInput: { i: "x".repeat(300) } }, { rawInput: { command: "ls" } }, { rawInput: { i: "   " } }, { input: { i: "from input" } },
];
for (const u of tiCases) { for (const cap of [4096, 5]) add("tool_input", { u, cap }, toolInput(u, cap)); add("tool_intent", u, toolIntent(u)); }

// ---------- turn_pending ----------
const pcCases: Record<string, unknown>[] = [
  { title: "Map the callers", rawInput: { agent: "scout", task: "x" } }, { rawInput: { context: "c", tasks: [{ agent: "scout", task: "a" }, { task: "b" }, { agent: "scout", task: "c" }] } }, { kind: "execute", title: "cargo build" },
  { kind: "read", title: "read" }, { kind: "Read", title: "read" }, {}, { kind: "execute", title: "x".repeat(200) }, { title: "t", rawInput: { op: "done", task: "Ship" } }, { rawInput: { name: "N", task: "t" } },
  { rawInput: { tasks: [{ agent: "x" }] } }, { kind: "k", title: "é".repeat(120) }, { title: "  ", kind: "" }, { rawInput: { tasks: [] } }, { rawInput: { agent: " a ", task: "" , name: " n "} }, { rawInput: { op: "x", agent: "a", task: "t" } },
];
for (const u of pcCases) { add("pending_label", u, pend.pendingLabel(u)); add("parse_task_call", (u as any).rawInput ?? null, pend.parseTaskCall((u as any).rawInput)); }
for (const ri of [{ agent: "scout", task: "t" }, { name: "N", task: "t" }, { op: "done", task: "S" }, { path: "a.ts" }, null, 5, "s", [1]]) add("parse_task_call", ri, pend.parseTaskCall(ri));
type POp = { op: string; u?: Record<string, unknown>; now?: number; cap?: number };
const pScen: POp[][] = [
  [{ op: "track", u: { toolCallId: "a", kind: "execute", title: "build" }, now: 1000 }, { op: "track", u: { toolCallId: "b", rawInput: { agent: "scout", task: "x" } }, now: 2000 }, { op: "snap", now: 10000 }, { op: "settle", u: { toolCallId: "a", status: "in_progress" } }, { op: "snap", now: 10000 }, { op: "settle", u: { toolCallId: "a", status: "completed" } }, { op: "snap", now: 10000 }],
  [{ op: "track", u: { kind: "read" }, now: 0 }, { op: "track", u: { toolCallId: "x", status: "completed", kind: "read" }, now: 0 }, { op: "settle", u: { toolCallId: "ghost", status: "completed" } }, { op: "snap", now: 5 }],
  [{ op: "track", u: { toolCallId: 7, kind: "read" }, now: 0 }, { op: "snap", now: 3 }, { op: "settle", u: { toolCallId: 7, status: "cancelled" } }, { op: "snap", now: 3 }],
  ...["completed", "failed", "rejected", "cancelled", "canceled", "pending", "weird"].map((st) => [{ op: "track", u: { toolCallId: "a" }, now: 1 }, { op: "settle", u: { toolCallId: "a", status: st } }, { op: "snap", now: 9 }] as POp[]),
  [{ op: "track", u: { toolCallId: "a", kind: "A" }, now: 5 }, { op: "track", u: { toolCallId: "b", kind: "B" }, now: 5 }, { op: "track", u: { toolCallId: "c", kind: "C" }, now: 50 }, { op: "snap", now: 10 }, { op: "snap", now: 10, cap: 1 }],
  [{ op: "track", u: { toolCallId: "a", kind: "A" }, now: 5 }, { op: "track", u: { toolCallId: "b", kind: "B" }, now: 1 }, { op: "track", u: { toolCallId: "a", kind: "A2" }, now: 3 }, { op: "snap", now: 10 }],
  [{ op: "track", u: { toolCallId: "", kind: "A" }, now: 5 }, { op: "track", u: { toolCallId: null, kind: "A" }, now: 5 }, { op: "snap", now: 10 }],
  [...Array.from({ length: 9 }, (_, i) => ({ op: "track", u: { toolCallId: `c${i}`, kind: `k${i}` }, now: i * 10 }) as POp), { op: "snap", now: 1000 }],
];
for (const ops of pScen) {
  const open = new Map<string, any>(); const snaps: unknown[] = [];
  for (const o of ops) {
    if (o.op === "track") pend.trackToolCall(open, o.u, o.now);
    else if (o.op === "settle") pend.settleToolCall(open, o.u);
    else snaps.push({ size: open.size, snap: o.cap === undefined ? pend.pendingSnapshot(open, o.now!) : pend.pendingSnapshot(open, o.now!, o.cap) });
  }
  add("pending_tracker", { ops }, snaps);
}

// ---------- turn_recovery ----------
type TOp = { op: string; name?: string; throwOn?: string; ev?: Record<string, unknown>; text?: string; sid?: string; end?: Record<string, unknown>; id?: string; turnId?: string | null; requestId?: string | null };
const ex = (n: string, id: string, detail = "") => ({ op: "emit", ev: { type: "permission", id, detail } });
const tok = (t: string) => ({ op: "emit", ev: { type: "token", text: t } });
const trScen: { prompt: string; sid: string | null; req: string | null; pending: { label: string; elapsedMs: number }[]; ops: TOp[] }[] = [
  { prompt: "p", sid: "s", req: null, pending: [], ops: [{ op: "attach", name: "a" }, { op: "text", text: "first" }, tok("first"), { op: "detach", name: "a" }, { op: "text", text: "first more" }, tok(" more"), { op: "attach", name: "b" }, { op: "finish" }, { op: "snap" }] },
  { prompt: "p", sid: null, req: "r1", pending: [{ label: "read", elapsedMs: 1 }], ops: [ex("", "resolved", "ans"), ex("", "pending", "old"), { op: "resolve", id: "resolved" }, { op: "resolve", id: "unknown" }, ex("", "pending", "cur"), tok("x"), { op: "attach", name: "a" }, { op: "detach", name: "a" }, { op: "resolve", id: "pending" }, { op: "attach", name: "b" }, ex("", "unfinished"), { op: "finish" }, { op: "attach", name: "c" }, { op: "snap" }] },
  { prompt: "p", sid: "s", req: null, pending: [], ops: [{ op: "text", text: "the answer" }, { op: "finish" }, { op: "attach", name: "late" }, tok("after"), { op: "snap" }] },
  ...["snapshot", "token", "done"].map((on) => ({ prompt: "p", sid: "s", req: null, pending: [], ops: [{ op: "attach", name: "bad", throwOn: on }, { op: "attach", name: "ok" }, tok("first"), { op: "count" }, tok("second"), { op: "text", text: "complete" }, { op: "finish" }, { op: "count" }] as TOp[] })),
  { prompt: "p", sid: "s", req: null, pending: [], ops: [{ op: "attach", name: "a" }, { op: "attach", name: "b" }, { op: "attach", name: "c" }, { op: "text", text: "final" }, { op: "finish", end: { model: "m", usageLimit: true } }, { op: "finish", end: { model: "other" } }, tok("ignored"), { op: "count" }, { op: "attach", name: "late" }] },
  { prompt: "p", sid: "s", req: "cur", pending: [], ops: [{ op: "matches", turnId: null, requestId: "cur" }, { op: "matches", turnId: null, requestId: "other" }, { op: "matches", turnId: null, requestId: null }, { op: "matches", turnId: "", requestId: "cur" }, { op: "matches", turnId: "own", requestId: "other" }, { op: "matches", turnId: "nope", requestId: "cur" }, { op: "finish" }, { op: "matches", turnId: null, requestId: "cur" }] },
  { prompt: "p", sid: "s", req: null, pending: [], ops: [{ op: "matches", turnId: null, requestId: "cur" }, { op: "matches", turnId: null, requestId: null }, { op: "snap" }] },
  { prompt: "é日", sid: "s", req: null, pending: [{ label: "a", elapsedMs: 5 }, { label: "b", elapsedMs: 2 }], ops: [{ op: "snap" }, { op: "setsid", sid: "resolved" }, { op: "snap" }, { op: "finish" }, { op: "snap" }] },
  { prompt: "p", sid: "s", req: null, pending: [], ops: [{ op: "attach", name: "a", throwOn: "snapshot" }, { op: "count" }, ex("", "k", "d"), { op: "attach", name: "b" }, { op: "finish", end: {} }] },
  { prompt: "p", sid: "s", req: null, pending: [], ops: [{ op: "emit", ev: { type: "permission", detail: "no id" } }, { op: "attach", name: "a" }, { op: "finish" }] },
  { prompt: "p", sid: "s", req: null, pending: [], ops: [ex("", "a", "1"), ex("", "b", "2"), ex("", "a", "3"), { op: "attach", name: "x" }, { op: "resolve", id: "a" }, { op: "attach", name: "y" }] },
];
for (const sc of trScen) {
  const t: any = new LiveTurn(sc.prompt, sc.sid, () => sc.pending, sc.req ?? undefined);
  const logs: Record<string, unknown[]> = {}; const atts: Record<string, { detach: () => void }> = {}; const probes: unknown[] = [];
  const norm = (e: any) => (e.type === "turn-snapshot" ? { ...e, snapshot: { ...e.snapshot, turnId: "T", startedAt: 0 } } : e);
  for (const o of sc.ops) {
    if (o.op === "attach") { logs[o.name!] = []; atts[o.name!] = t.attach((e: any) => { logs[o.name!]!.push(norm(e)); if (o.throwOn && (e.type === o.throwOn || (o.throwOn === "snapshot" && e.type === "turn-snapshot"))) throw new Error("x"); }); }
    else if (o.op === "detach") atts[o.name!]!.detach();
    else if (o.op === "emit") t.emit(o.ev);
    else if (o.op === "text") t.text = o.text;
    else if (o.op === "setsid") t.sessionId = o.sid;
    else if (o.op === "resolve") t.resolvePermission(o.id);
    else if (o.op === "finish") t.finish(o.end);
    else if (o.op === "count") probes.push({ subscribers: t.subscriberCount, running: t.running });
    else if (o.op === "snap") { const s = t.snapshot(); probes.push({ snapshot: { ...s, turnId: "T", startedAt: 0 }, status: { ...t.status(), turnId: "T", startedAt: 0 } }); }
    else if (o.op === "matches") probes.push({ matches: t.matches(o.turnId === "own" ? t.turnId : o.turnId ?? undefined, o.requestId ?? undefined) });
  }
  probes.push({ subscribers: t.subscriberCount, running: t.running });
  add("live_turn", { scenario: sc }, { logs, probes });
}

// ---------- interject_store ----------
// A text is a string, or [unit, count, suffix] for long ones.
type IText = string | [string, number, string];
type IOp = { op: string; t?: string; from?: string; name?: string; text?: IText; state?: { running: boolean | null; live: boolean }; key?: number };
const itext = (t: IText) => (typeof t === "string" ? t : t[0].repeat(t[1]) + t[2]);
const add8 = (t: string): IOp[] => Array.from({ length: 8 }, (_, i) => ({ op: "add", t, text: `n${i}` }));
const peer8 = (t: string): IOp[] => Array.from({ length: 8 }, (_, i) => ({ op: "peer", t, from: "c", name: "n", text: `p${i}` }));
const iScen: IOp[][] = [
  [{ op: "add", t: "master", text: "  first  " }, { op: "add", t: " master ", text: "second" }, { op: "count", t: "master" }, { op: "drain", t: "master" }, { op: "drain", t: "master" }, { op: "count", t: "master" }],
  ["", "  ", "\u0085", "\uFEFF"].map((t) => ({ op: "add", t, text: "x" })),
  ["", " \n\t ", "\uFEFF", "\u0085", "\u00a0a\u2028"].map((text) => ({ op: "add", t: "m", text })).concat([{ op: "drain", t: "m" } as any]),
  [{ op: "add", t: "m", text: ["x", 4000, ""] }, { op: "add", t: "m", text: ["y", 4001, ""] }, { op: "add", t: "m", text: ["\u{1F600}", 2000, ""] }, { op: "add", t: "m", text: ["\u{1F600}", 2000, "a"] }, { op: "add", t: "m", text: [" ", 3, "z"] }, { op: "count", t: "m" }],
  [...add8("l"), { op: "add", t: "l", text: "ninth" }, { op: "add", t: "k", text: "other" }, { op: "drain", t: "l" }, { op: "add", t: "l", text: "again" }],
  [null, false, true].flatMap((running) => [true, false].map((live) => ({ op: "add", t: "s", text: "v", state: { running, live } }) as IOp)).concat([{ op: "drain", t: "s" }]),
  [{ op: "add", t: "s", text: "", state: { running: null, live: true } }, { op: "add", t: "", text: "x", state: { running: null, live: true } }, ...add8("f"), { op: "add", t: "f", text: "x", state: { running: false, live: true } }],
  [{ op: "add", t: "m", text: HEALTH_PROBE_NOTE }, { op: "add", t: "m", text: "one" }, { op: "add", t: "m", text: HEALTH_PROBE_NOTE + " not quite" }, { op: "add", t: "m", text: "two\nlines" }, { op: "carry", t: "m" }, { op: "carry", t: "m" }],
  [{ op: "add", t: "m", text: HEALTH_PROBE_NOTE }, { op: "carry", t: " m " }, { op: "count", t: "m" }],
  [{ op: "add", t: "b", text: "operator" }, { op: "peer", t: " b ", from: " a ", name: "  ", text: "  hi  " }, { op: "peer", t: "b", from: "a", name: "alpha", text: "again" }, { op: "drainPeer", t: "b" }, { op: "drainPeer", t: "b" }, { op: "count", t: "b" }],
  [{ op: "peer", t: "", from: "a", text: "x" }, { op: "peer", t: "b", from: " ", text: "x" }, { op: "peer", t: "a", from: " a ", text: "x" }, { op: "peer", t: "b", from: "a", text: " " }, { op: "peer", t: "b", from: "a", text: ["x", 4001, ""] }, { op: "peer", t: "a", from: "a", text: "" }],
  [...peer8("q"), { op: "peer", t: "q", from: "c", name: "n", text: "ninth" }, { op: "expect", t: "q", from: "a", key: 1 }, { op: "peer", t: "q", from: "a", name: "A", text: "through" }, { op: "take", key: 1 }],
  [{ op: "peer", t: "a", from: "b", name: "beta", text: "1" }, { op: "peer", t: "a", from: "m", name: "main", text: "2" }, { op: "peer", t: "a", from: "b", name: "beta", text: "3" }, { op: "await", t: "a", from: " b " }, { op: "await", t: "a", from: "b" }, { op: "await", t: "a", from: "b" }, { op: "drainPeer", t: "a" }],
  [{ op: "expect", t: "a", from: "c", key: 1 }, { op: "expect", t: "a", from: "b", key: 2 }, { op: "expect", t: "a", from: "b", key: 3 }, { op: "peer", t: "a", from: "b", name: "n", text: "one" }, { op: "take", key: 2 }, { op: "take", key: 3 }, { op: "take", key: 1 }, { op: "peer", t: "a", from: "b", name: "n", text: "late" }, { op: "drainPeer", t: "a" }],
  [{ op: "await", t: "", from: "b" }, { op: "await", t: "a", from: " " }, { op: "await", t: "a", from: "b" }],
];
for (const ops of iScen) {
  ij.__resetInterjects();
  const pending = new Map<number, Promise<unknown>>();
  const res: unknown[] = [];
  for (const o of ops) {
    if (o.op === "add") res.push(ij.addInterject(o.t!, itext(o.text!), o.state));
    else if (o.op === "drain") res.push(ij.drainInterjects(o.t!));
    else if (o.op === "carry") res.push(ij.carryPendingNotes(o.t!));
    else if (o.op === "count") res.push(ij.pendingInterjectCount(o.t!));
    else if (o.op === "peer") res.push(ij.addPeerNote(o.t!, o.from!, o.name ?? "", itext(o.text!)));
    else if (o.op === "drainPeer") res.push(ij.drainPeerNotes(o.t!));
    else if (o.op === "await") res.push(await ij.awaitPeerReply(o.t!, o.from!, 0));
    else if (o.op === "expect") pending.set(o.key!, ij.awaitPeerReply(o.t!, o.from!, 5));
    else res.push(await pending.get(o.key!)!);
  }
  add("interject_store", { ops }, res);
}
ij.__resetInterjects();

// ---------- write ----------
const out = join(here, "..", "tests", "fixtures", "differential.json");
mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, JSON.stringify(fx, null, 1) + "\n");
rmSync(scratch, { recursive: true, force: true });
console.log(Object.entries(fx).map(([k, v]) => `${k}:${v.length}`).join(" "));
