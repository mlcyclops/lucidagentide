// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// Golden fixtures for the Rust Ask Lucid attachments (native/crates/lucid-ui/src/areas/ask_lucid/attach.rs,
// image_card.rs). Every value comes from the real TypeScript: the kind table, the tray rules, the composer's
// image checks, the "+" policy clamp, the note lines, the image card rules, and a real `stageAttachment` into a
// temp folder wrapped the way dev.ts POST /api/attachments answers.
// Run from the repo root: bun native/fixtures/lucid-ui/ask_lucid/attach_gen.ts > native/fixtures/lucid-ui/ask_lucid/attach_golden.json

import { mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { attachExt, attachKindOf, attachRefusal, formatBytes } from "../../../../desktop/attach_kinds.ts";
import { ATTACH_DISABLED, stageAttachment } from "../../../../desktop/attachments.ts";
import { shotSkipLine } from "../../../../desktop/ask_lucid_shot.ts";
import { attachedLine, seenLine } from "../../../../desktop/renderer/ask_lucid_panel.ts";
import { answerAskLucid, type AskDeps } from "../../../../desktop/ask_lucid_service.ts";
import { ndjsonStream } from "../../../../desktop/chat_stream.ts";
import { effectivePolicy, folderDropNote, isRoutedImage, plusMenuItems } from "../../../../desktop/renderer/attach_ui.ts";
import { acceptAttachment, type Attachment } from "../../../../desktop/renderer/composer_attachments.ts";
import { imageCardState, imageForAction, pathBreakParts, pathFileName, readSavedImageModel, IMAGE_MODEL_KEY } from "../../../../desktop/renderer/ask_image_card.ts";

const names = ["report.PDF", "notes.md", "a.tar.gz", ".env", "photo.JPG", "old.doc", "setup.exe", "x.7z", "README", "dir/sub/data.yaml", "weird.qqq", "trailing."];
const kinds = names.map((n) => ({ name: n, ext: attachExt(n), ...attachKindOf(n), refusal: attachRefusal(n) }));
const bytes = [0, 812, 1023, 1024, 10 * 1024 - 1, 10 * 1024, 14_540, 1024 * 1024 - 1, 3_250_585, 10_752, 1_310_720, 2_560, -1].map((n) => ({ n, s: formatBytes(n) }));
const policies = [
  null,
  { enabled: true, files: 500, bytes: 1e12, retentionDays: 30 },
  { enabled: true, files: 3.7, bytes: 1000.9, retentionDays: 0 },
  { enabled: true, files: 0, bytes: 10, retentionDays: 7 },
  { enabled: false, files: 4, bytes: 10, retentionDays: 7 },
].map((p) => ({ in: p, out: effectivePolicy(p as never) }));
const routed = [["logo.svg", "image/svg+xml"], ["photo.heic", "image/heic"], ["photo.jpg", "image/jpeg"], ["", "image/png"], ["notes.md", "image/png"], ["a.GIF", "image/GIF"], ["a.png", ""]].map(([n, m]) => ({ name: n, mime: m, routed: isRoutedImage(n!, m!) }));
const folders = [0, 1, 3].map((n) => ({ n, note: folderDropNote(n, false) }));
const shots = [null, "sent", "off", "none", "screen-not-sent", "screen-withheld", "secret-on-screen", "model-refused"].map((s) => ({ skip: s, line: shotSkipLine(s as never) }));
const attached = [undefined, "sent", "model-refused"].map((a) => ({ attached: a ?? null, line: attachedLine(a as never) }));

const six: Attachment[] = Array.from({ length: 6 }, (_, i) => ({ id: `a${i}`, dataUrl: "", mimeType: "image/png", bytes: 1 }));
const big = "A".repeat(Math.ceil((12 * 1024 * 1024 + 3) / 3) * 4);
const accept = [
  { count: 0, url: "data:image/png;base64,iVBORw0KGgo=", name: " shot.png " },
  { count: 0, url: "data:image/jpg;base64,/9j/4AA=", name: "" },
  { count: 0, url: "data:text/html;base64,PGI+", name: "x.html" },
  { count: 6, url: "data:image/png;base64,iVBORw0KGgo=", name: "seventh.png" },
  { count: 0, url: `data:image/png;base64,${big}`, name: "huge.png" },
].map((c) => {
  const r = acceptAttachment(six.slice(0, c.count), c.url, "al_1", c.name);
  return { count: c.count, url: c.url.length > 200 ? "big" : c.url, name: c.name, ok: r.ok, reason: r.reason ?? null, mime: r.attachment?.mimeType ?? null, bytes: r.attachment?.bytes ?? null, kept: r.attachment?.name ?? null };
});

const opt = (id: string, recommended = false) => ({ id, label: `${id} label`, provider: "openai", why: `${id} why`, recommended });
const A = opt("gpt-image-2.6-sunburst", true);
const B = opt("gemini-nano-banana-2.1");
const C = opt("grok-imagine-image-2.0");
const card = [
  { view: null, saved: null },
  { view: { options: [] }, saved: null },
  { view: { options: [A], blocked: "CUI lockdown is on." }, saved: A.id },
  { view: { options: [B] }, saved: null },
  { view: { options: [A, B, C] }, saved: C.id },
  { view: { options: [B] }, saved: A.id },
  { view: { options: [A, B] }, saved: "gone" },
  { view: { options: [A, B, C] }, saved: null },
].map((c) => ({ ...c, state: imageCardState(c.view as never, c.saved) }));
const saved = ["gpt-image-1", "<script>", "", "a".repeat(80), "a".repeat(81), "x:y.z-1_2"].map((v) => ({ value: v, read: readSavedImageModel({ getItem: (k: string) => (k === IMAGE_MODEL_KEY ? v : null) }) }));
const png = "data:image/png;base64,iVBORw0KGgo=";
const jpg = "data:image/jpg;base64,/9j/4AA=";
const action = [1, 2, 0, 3, -1, 1.5].map((n) => ({ n, r: imageForAction([png, jpg, "data:text/html;base64,PGI+"].slice(0, n === 3 ? 3 : 2), n) }));
const paths = ["C:\\Users\\operator\\.omp\\ask-lucid\\images\\2026-11-15\\m3x-1a2b.png", "/home/u/.omp/ask-lucid/images/x.webp", "", "plain.png", "a//b\\\\c"].map((p) => ({ path: p, parts: pathBreakParts(p), name: pathFileName(p) }));

// A real stage, answered the way dev.ts POST /api/attachments answers ({ ok, data: r, error? }).
const root = join(tmpdir(), "al-attach-golden");
rmSync(root, { recursive: true, force: true });
mkdirSync(root);
const deps = { root, scan: async () => ({ block: false, reason: "" }), now: () => Date.UTC(2026, 11, 21), newId: () => "att-0123456789abcdef01" };
const stage = async (name: string, text: string, sourcePath?: string) => {
  const r = await stageAttachment({ name, data: new TextEncoder().encode(text), ...(sourcePath ? { sourcePath } : {}) }, deps as never);
  return JSON.stringify({ ok: r.ok, data: r, ...(r.ok ? {} : { error: r.error }) });
};
const stageOk = await stage("notes.md", "# Notes\n\nThe build is green.\n", "/home/u/notes.md");
const stageRefused = await stage("tool.exe", "MZ");
const stageOff = JSON.stringify({ ok: false, error: ATTACH_DISABLED, data: { ok: false, error: ATTACH_DISABLED } });
rmSync(root, { recursive: true, force: true });
// What the bridge posts for a file (attachmentStage(f) = post("/api/attachments", f), f built by the tray).
const bytesIn = new Uint8Array([0, 1, 2, 250, 251, 252, 253, 254, 255, 77]);
const stageRequest = JSON.stringify({ name: "notes.md", dataBase64: Buffer.from(bytesIn).toString("base64"), sourcePath: "/home/u/notes.md" });

// ASK-062: CUI lockdown leaves no model. The real service, streamed as the route streams it.
const LOCKDOWN = "CUI lockdown is on and no allowed model is set up for Ask Lucid.";
let audited = "";
const lockDeps: AskDeps = {
  fleetStatus: async () => ({ lanes: [] }),
  orbit: () => null,
  knowledge: async () => [],
  scan: async () => ({ block: false, reason: "" }),
  pinModel: () => ({ ok: false, error: LOCKDOWN }),
  onLockdownBlock: (r) => { audited = r; },
  complete: async () => "never",
  now: () => 1_000,
} as AskDeps;
const lockdownBody = await ndjsonStream("ask-lucid", async (emit) => {
  emit({ type: "reply", data: await answerAskLucid("What is going on?", [], { ...lockDeps, onPhase: (p, m) => emit({ type: "phase", phase: p, ...(m ? { model: m } : {}) }) }) });
}).text();
// ASK-071, ASK-072: an answer whose picture was skipped and whose images the model refused.
const notesReply = { ok: true, reply: "I answered from your text.", model: "anthropic/claude-haiku-4-5", seen: { lanes: 1, tasks: 0, hits: 0, screen: 2 }, withheld: [], picture: "secret-on-screen", attached: "model-refused" };
const notesBody = JSON.stringify({ type: "reply", data: notesReply });
const notes = { body: notesBody, meta: seenLine(notesReply as never), lines: [shotSkipLine("secret-on-screen"), attachedLine("model-refused")] };

const menu = plusMenuItems({ pick: () => {}, knowledge: () => {} }).map((i) => ({ id: i.id, label: i.label, tip: i.tip }));

console.log(JSON.stringify({ kinds, bytes, policies, routed, folders, shots, attached, accept, card, saved, action, paths, stageOk, stageRefused, stageOff, stageRequest, stageBytes: [...bytesIn], menu, lockdown: { body: lockdownBody, error: LOCKDOWN, audited }, notes }, null, 2));
