// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group security-review with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): the Rust program marks the blocks and the reviewed rows, the engine's panel shows the marks and its
// audit gets each act. Every caller and every odd body is then tried again with the engine alone and compared. Every
// record is made up. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_security_review.ts BINARY'

import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

const L = await lucid(() => "");
const { home, port, ask, reply } = L;
const UI = "ui".padEnd(64, "0");
const omp = join(home, ".omp");
const [blocks, acks, audit] = ["lucid-blocks.jsonl", "lucid-sec-acks.jsonl", "lucid-audit.jsonl"].map((f) => join(omp, f)) as [string, string, string];

interface Block { id: string; status: string; reviewer?: string }
interface Panel { live: { quarantined: Block[]; approved: Block[]; dismissed: Block[]; total: number }; acks: { artifacts: Record<string, unknown>; findingsSeen: number | null } }

const block = (id: string, severity = "high") => `${JSON.stringify({ id, tool: "write", severity, findings: "made up", reason: `made up ${id}`, sessionId: "s", at: "2027-01-01T00:00:00.000Z", status: "quarantined" })}\n`;
const audited = (): string[] => (existsSync(audit) ? readFileSync(audit, "utf8").split("\n").filter(Boolean) : []);
const panel = async () => (await reply<Panel>("/api/security")).data;

const CALLERS: [string, Record<string, string>, string][] = [
  ["the app", { "x-lucid-token": UI }, ""],
  ["the app's own page", { "x-lucid-token": UI, origin: `http://127.0.0.1:${port}` }, ""],
  ["nobody", {}, ""],
  ["a wrong token", { "x-lucid-token": "x".repeat(64) }, ""],
  ["the token in the address", {}, `?t=${UI}`],
  ["another page", { "x-lucid-token": UI, origin: "https://evil.example" }, ""],
  ["another host name", { "x-lucid-token": UI, host: "evil.example" }, ""],
  ["the agent", { "x-lucid-agent-token": "y".repeat(64) }, ""],
  ["a guest", { authorization: `Bearer ${"z".repeat(64)}` }, ""],
];

/** What every caller and every odd body gets, as status and body. None of it changes a ledger. */
async function told(): Promise<string[]> {
  const out: string[] = [];
  const one = async (who: string, headers: Record<string, string>, path: string, method: string, body?: string) => {
    const r = await fetch(`http://127.0.0.1:${port}${path}`, { method, body, headers: { "content-type": "application/json", ...headers }, signal: AbortSignal.timeout(60_000) });
    out.push(`${who}: ${method} ${path.split("?")[0]} ${body} ${r.status} ${await r.text()}`);
  };
  for (const [who, headers, query] of CALLERS) {
    for (const act of ["approve", "dismiss", "ack"]) await one(who, headers, `/api/security/${act}${query}`, "POST", '{"id":"nobody","ids":[" "]}');
  }
  for (const body of ["null", "no json", "{}", '{"id":7}', '{"ids":"x"}', "[]"]) {
    for (const act of ["approve", "dismiss", "ack"]) await one("the app", { "x-lucid-token": UI }, `/api/security/${act}`, "POST", body);
  }
  return out;
}

await L.run(async () => {
  mkdirSync(omp, { recursive: true });
  writeFileSync(blocks, block("b1", "critical") + block("b2") + block("b3", "medium") + block("b4", "low"));
  const door = await L.start();
  const post = <T>(act: string, body?: unknown) => reply<T>(`/api/security/${act}`, "POST", body);

  const first = await panel();
  check("the panel shows the blocks", first.live.quarantined.length === 4, first.live);
  const approved = await post<Block>("approve", { id: "b1" });
  check("Rust releases a block", approved.by === "rust" && approved.data.status === "approved" && approved.data.reviewer === "user", approved);
  check("only once", (await post("approve", { id: "b1" })).data === null);
  const dismissed = await post<Block>("dismiss", { id: "b2" });
  check("Rust takes one out of the queue", dismissed.by === "rust" && dismissed.data.status === "dismissed", dismissed);
  // A block the engine records while Rust owns the marks.
  appendFileSync(blocks, block("b5"));
  const all = await post<{ dismissed: number; blocks: Block[] }>("dismiss-all");
  check("and the rest, with the one that came since", all.by === "rust" && all.data.dismissed === 3, all.data);
  const marked = await panel();
  check("the engine sees what Rust marked", marked.live.approved.map((b) => b.id).join() === "b1" && marked.live.dismissed.length === 4 && marked.live.quarantined.length === 0, marked.live);

  const acked = await post<{ acked: number; findingsSeen: number | null }>("ack", { ids: ["art-1", "art-2", "art-1", ""] });
  check("Rust notes what was reviewed", acked.by === "rust" && acked.data.acked === 3 && acked.data.findingsSeen === null, acked);
  check("the engine sees it", Object.keys((await panel()).acks.artifacts).sort().join() === "art-1,art-2");
  const seen = await post<{ acked: number; findingsSeen: number | null }>("ack", { ids: ["art-3"], findings: true });
  check("the findings count is the engine's to note", seen.by === "typescript" && seen.data.acked === 1 && seen.data.findingsSeen === 0, seen);
  check("its line stands beside Rust's", readFileSync(acks, "utf8").split("\n").filter((l) => l.includes('"artifact"')).length === 3 && Object.keys((await panel()).acks.artifacts).length === 3);

  const kinds = () => audited().map((l) => JSON.stringify(JSON.parse(l))).join("\n");
  const count = (word: string) => kinds().split(word).length - 1;
  await until("the audit", async () => count("block_approved") === 1 && count("block_dismissed") === 4 && count("artifact_reviewed") === 3);
  check("each act is audited once", true);

  // More acts than the queue of records holds, while the engine is away.
  appendFileSync(blocks, Array.from({ length: 300 }, (_, i) => block(`many${i}`)).join(""));
  const children = (await Bun.$`pgrep -P ${door.pid}`.text()).split("\n").filter(Boolean);
  for (const pid of children) if ((await Bun.$`ps -o command= -p ${pid}`.nothrow().text()).includes("dev.ts")) process.kill(Number(pid), "SIGKILL");
  await until("the engine gone", async () => !(await ask("GET", "/api/health")).ok);
  const many = await post<{ dismissed: number }>("dismiss-all");
  check("Rust takes all of them out while the engine is away", many.by === "rust" && many.data.dismissed === 300, many.data.dismissed);
  await until("every act in the audit", async () => count("block_dismissed") === 304);
  check("none of them is lost", true);

  const ledgers = () => readFileSync(blocks, "utf8") + readFileSync(acks, "utf8");
  const before = ledgers();
  const ours = await told();
  const strangers = ours.filter((l) => /^(nobody|a wrong token|the token in the address|another page|another host name|the agent|a guest):/.test(l));
  check("no stranger is answered", strangers.length === 21 && strangers.every((l) => / 403 /.test(l)), strangers);

  await L.give(door, { "security-review": "typescript" });
  await until("the engine's group", async () => (await post("approve", { id: "nobody" })).by === "typescript");
  const theirs = await told();
  const different = ours.flatMap((l, i) => (l === theirs[i] ? [] : [`rust: ${l} | typescript: ${theirs[i]}`]));
  check("every caller and odd body is told the same", different.length === 0, different);
  check("and none of it changed a ledger", ledgers() === before);
  const engine = await post("approve", { id: "b2" });
  check("the engine reads what Rust wrote", engine.by === "typescript" && (engine.data as Block).status === "approved", engine);
  await L.stop(door);
});
