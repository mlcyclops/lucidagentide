// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "attachments" with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): every route of the group through the public port, the PDF text and the audit record asked of the
// engine, what a chat turn of the engine makes of a file the front door staged, the retention run, and the way to the
// TypeScript engine and back. Home, data root and workspace are temporary folders and the agent is the house fake one.
// Takes a little over two minutes. Run by hand like real_engine.ts, with python3 for the scanner:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_attachments.ts BINARY'

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { StagedAttachment, StageResult } from "../../../../desktop/attach_kinds.ts";
import { check, lucid, until, type Door } from "./real_common.ts";

const L = await lucid((root) => {
  const steps = join(root, "steps.json");
  writeFileSync(steps, JSON.stringify({ chat: true, prompts: {} }));
  return `Object.assign(process.env, ${JSON.stringify({ FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: steps, FAKE_ACP_TRACE: join(root, "trace") })});`;
});
const { root, home, ask, reply } = L;

const PDF = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj\n4 0 obj<</Length 44>>stream\nBT /F1 12 Tf 10 100 Td (Hello PDF) Tj ET\nendstream endobj\n5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";

const stage = (name: string, text: string) => reply<StageResult>("/api/attachments", "POST", { name, dataBase64: Buffer.from(text).toString("base64") });
const describe = (ids: string[]) => reply<{ attachments: StagedAttachment[]; missing: string[] }>("/api/attachments/describe", "POST", { ids });
const remove = (id: string) => reply<{ removed: boolean }>("/api/attachments/remove", "POST", { id });
const kept = async (name: string, text: string): Promise<StagedAttachment & { by: string }> => {
  const { by, data } = await stage(name, text);
  if (!data.ok) throw new Error(`FAIL: ${name} ${data.error}`);
  return { ...data.attachment, by };
};
/** A chat turn with these files, and what the agent was sent. */
const turn = async (text: string, attachments: string[]): Promise<string> => {
  const answer = await (await ask("POST", "/api/chat", { text, attachments })).text();
  check(`a turn: ${text}`, answer.includes('"done"') && !answer.includes('"error"'), answer);
  return readFileSync(join(root, "trace"), "utf8");
};

const old = join(home, ".omp", "attachments", "2001-01-01", "att-old");
mkdirSync(old, { recursive: true });
writeFileSync(join(old, "meta.json"), JSON.stringify({ createdAt: "2001-01-01T00:00:00.000Z" }));

await L.run(async () => {
  let door: Door = await L.start();
  const started = Date.now();

  console.log("\nevery route of the group, through the public port");
  const policy = await reply<{ enabled: boolean; files: number }>("/api/attachments/policy");
  check("GET /api/attachments/policy: the front door's own", policy.by === "rust" && policy.data.enabled && policy.data.files === 10, policy);
  const text = await kept("notes.txt", "the marker is plumage");
  check("POST /api/attachments: a text file", text.by === "rust" && text.kind === "text" && readFileSync(text.stagedPath, "utf8") === "the marker is plumage", text);
  const pdf = await kept("page.pdf", PDF);
  check("a PDF, its text from the engine's reader", pdf.by === "rust" && pdf.pages === 1 && readFileSync(join(pdf.stagedPath, "..", "text.txt"), "utf8") === "Hello PDF", pdf);
  const refused = await ask("POST", "/api/attachments", { name: "tags.txt", dataBase64: Buffer.from("hidden \u{e0041}\u{e0042} words").toString("base64") });
  const held = await refused.json() as { data: StageResult }; // the route's own answer
  check("a file the scan blocks is not kept", refused.status === 200 && !refused.headers.has("date") && !held.data.ok && held.data.blocked === true, held);
  const audit = await until("the audit record", async () => readFileSync(join(home, ".omp", "lucid-audit.jsonl"), "utf8").split("\n").find((l) => l.includes('"value":"attachment"')));
  check("and the engine has its audit record", audit.includes("scanner_block") && audit.includes("tags.txt: quarantined"), audit);
  const known = await describe([text.id, pdf.id, "att-none"]);
  check("POST /api/attachments/describe", known.by === "rust" && known.data.attachments.map((a) => a.name).join() === "notes.txt,page.pdf" && known.data.missing.join() === "att-none", known);
  const sent = await turn("read these", [text.id, pdf.id]);
  check("a turn of the engine reads what the front door staged", sent.includes("the marker is plumage") && sent.includes("Hello PDF"));
  const gone = await kept("gone.txt", "x");
  const removed = await remove(gone.id);
  check("POST /api/attachments/remove", removed.by === "rust" && removed.data.removed && !existsSync(gone.stagedPath), removed);
  for (const path of ["/api/attachments", "/api/attachments/describe", "/api/attachments/remove", "/api/attachments/policy"]) {
    const get = path.endsWith("policy");
    const bare = await fetch(`${new URL((await ask("GET", "/api/health")).url).origin}${path}`, { method: get ? "GET" : "POST", headers: { "content-type": "application/json" }, body: get ? undefined : "{}" });
    check(`${path} without a token`, bare.status === 403, bare.status);
  }
  const direct = await L.direct("/api/attachments/policy");
  check("the engine itself refuses the group", direct.status === 409 && (await direct.text()).includes('"not_owner"'), direct.status);

  console.log("\nthe retention run, two minutes after the start");
  while (existsSync(old) && Date.now() - started < 180_000) await Bun.sleep(1000);
  check("the old folder and its day are gone", !existsSync(join(old, "..")), old);
  check("and the new ones stay", existsSync(text.stagedPath) && existsSync(pdf.stagedPath));

  console.log("\nthe way to the TypeScript engine");
  await L.give(door, { attachments: "typescript" });
  const back = await until("the engine to answer", async () => { const d = await describe([text.id, pdf.id]); return d.by === "typescript" ? d : null; });
  check("it reads what the front door staged", back.data.attachments.length === 2 && back.data.missing.length === 0, back);
  const theirs = await kept("theirs.txt", "from the engine");
  check("and stages", theirs.by === "typescript", theirs);
  const theirRemoval = await remove(pdf.id);
  check("and removes", theirRemoval.by === "typescript" && theirRemoval.data.removed && !existsSync(pdf.stagedPath), theirRemoval);

  console.log("\nand back");
  await L.stop(door);
  door = await L.start();
  const again = await describe([text.id, theirs.id]);
  check("the front door reads what the engine staged", again.by === "rust" && again.data.attachments.map((a) => a.name).join() === "notes.txt,theirs.txt", again);
  const last = await remove(theirs.id);
  check("and removes it", last.by === "rust" && last.data.removed && !existsSync(theirs.stagedPath), last);
  await L.stop(door);
});
