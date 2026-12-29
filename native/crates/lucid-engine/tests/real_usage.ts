// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "usage" with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): every route of the group through the public port, one writer of its two files, and the way to the
// TypeScript engine and back. Home, data root and workspace are temporary folders and the agent is the house fake one.
// Run by hand like real_engine.ts, from a checkout without agent_obs.duckdb:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_usage.ts BINARY'

import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer, type AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { handoffLine } from "../../../../desktop/engine_handoff.ts";
import { buildFakeOmp, isolatedHome } from "../../../../desktop/scripts/demo_fake_omp.ts";

const REPO = join(import.meta.dir, "..", "..", "..", "..");
const BINARY = process.argv[2];
if (!BINARY) throw new Error("usage: bun real_usage.ts <lucid-engine-rs>");
const DATABASE = join(REPO, "agent_obs.duckdb");
if (existsSync(DATABASE)) throw new Error(`run it from a checkout without ${DATABASE}`);
const UI = "ui".padEnd(64, "0");
const check = (what: string, ok: unknown, detail: unknown = ""): void => {
  if (!ok) throw new Error(`FAIL: ${what} ${JSON.stringify(detail)}`);
  console.log(`  ok  ${what}`);
};
const until = async <T>(what: string, probe: () => Promise<T>): Promise<NonNullable<T>> => {
  for (const end = Date.now() + 60_000; Date.now() < end; await Bun.sleep(100)) {
    const v = await probe().catch(() => null);
    if (v) return v;
  }
  throw new Error(`timed out waiting for ${what}`);
};

const root = mkdtempSync(join(tmpdir(), "lucid-usage-"));
const [data, home, ws, bin] = ["data", "home", join("home", "ws"), "bin"].map((d) => { const p = join(root, d); mkdirSync(p, { recursive: true }); return p; }) as [string, string, string, string];
const settings = join(data, "gui.json");
writeFileSync(settings, JSON.stringify({ workspace: ws }));
writeFileSync(join(ws, "a.txt"), "one\ntwo\n");
for (const args of [["init", "-q"], ["add", "a.txt"], ["commit", "-qm", "a"]]) {
  check(`git ${args[0]}`, Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", ...args], { cwd: ws }).success);
}
const omp = buildFakeOmp(join(root, "shim"), REPO, `require("node:fs").writeFileSync(${JSON.stringify(join(root, "child-"))} + process.pid + ".json", JSON.stringify(process.env));`);
writeFileSync(join(bin, "bwrap"), "#!/bin/sh\nexit 1\n", { mode: 0o755 }); // the fake agent needs this checkout and bun
const env: Record<string, string> = {};
for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
Object.assign(env, isolatedHome(home), {
  LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: omp, LUCID_JOB_OS_TASKS: "0",
  LUCID_ENGINE_HANDOFF: "stdin", PATH: [bin, dirname(process.execPath), env.PATH].join(delimiter),
});
const probe = createServer();
const listening = Promise.withResolvers<void>();
probe.listen(0, "127.0.0.1", listening.resolve);
await listening.promise;
const port = (probe.address() as AddressInfo).port;
probe.close();

const owners = join(root, "owners.json");
type Door = Bun.Subprocess<"pipe", "ignore", Bun.BunFile>;
/** A front door that names no owner: the built-in table. */
const start = async (): Promise<Door> => {
  writeFileSync(owners, "{}");
  const door: Door = Bun.spawn([BINARY, "--port", String(port), "--owners", owners, "--engine-folder", REPO, "--", process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: root, env, stdin: "pipe", stdout: "ignore", stderr: Bun.file(join(root, "log")) });
  door.stdin.write(handoffLine({ mainToken: UI }));
  await door.stdin.flush();
  await until("the engine", async () => (await ask("GET", "/api/health")).ok);
  return door;
};
const ask = (method: string, path: string, body?: unknown): Promise<Response> =>
  fetch(`http://127.0.0.1:${port}${path}`, { method, headers: { "x-lucid-token": UI, "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(30_000) });
interface Reply<T> { by: "rust" | "typescript"; data: T }
interface Usage { totals: { tokens: number }; files: number }
interface Activity { countedAt: string; workspaces: { added: number }[] }
interface Memory { session: { model: string } | null }
interface Meter { providers: { provider: string }[] }
/** A request of the group. The front door sets no date on an answer of its own, the engine does. */
const reply = async <T>(path: string, method = "GET", body?: unknown): Promise<Reply<T>> => {
  const r = await ask(method, path, body);
  const parsed = await r.json() as { ok: boolean; data: T }; // the engine's own answer; each check reads it
  if (r.status !== 200 || !parsed.ok) throw new Error(`FAIL: ${method} ${path} ${r.status} ${JSON.stringify(parsed)}`);
  return { by: r.headers.has("date") ? "typescript" : "rust", data: parsed.data };
};

const omps = join(home, ".omp", "agent");
const sessions = join(omps, "sessions", "w");
const session = (name: string, cwd: string, input: number, cost = 1): void => {
  mkdirSync(sessions, { recursive: true });
  const lines = [{ type: "session", id: name, cwd }, { type: "message", message: { model: `claude-${name}`, usage: { input, cost: { total: cost } } } }];
  writeFileSync(join(sessions, `2026_${name}.jsonl`), lines.map((l) => `${JSON.stringify(l)}\n`).join(""));
};
/** Empties a transcript and keeps its time: only the ledger store still knows what was in it. */
const forget = (name: string): void => {
  const file = join(sessions, `2026_${name}.jsonl`);
  check(`${name} is emptied`, Bun.spawnSync(["cp", "-p", file, `${file}.was`]).success);
  writeFileSync(file, "");
  check("with its time kept", Bun.spawnSync(["touch", "-r", `${file}.was`, file]).success);
};
const [ledger, activity] = ["lucid-usage-ledger.json", "lucid-code-activity.json"].map((f) => join(omps, f)) as [string, string];
const state = (): string => JSON.stringify([ledger, activity].map((f) => { const s = statSync(f); return [s.ino, s.mtimeMs, readFileSync(f, "utf8")]; }));

let door: Door | undefined;
try {
  session("a", ws, 7);
  session("m", REPO, 5);
  door = await start();
  check("a chat", (await (await ask("POST", "/api/chat", { text: "hello" })).text()).includes('"done"'));

  console.log("\nevery route of the group, through the public port");
  const first = await reply<Usage>("/api/usage");
  check("/api/usage: the front door's own", first.by === "rust" && first.data.totals.tokens === 12 && first.data.files === 2, first);
  const budget = await reply<null>("/api/budget");
  check("/api/budget: the front door's own", budget.by === "rust" && budget.data === null, budget);
  const counted = await reply<Activity>("/api/code-activity?count=1");
  check("/api/code-activity counted by the front door", counted.by === "rust" && counted.data.workspaces[0]?.added === 2, counted);
  const cached = await reply<Activity>("/api/code-activity");
  check("/api/code-activity remembered", cached.by === "rust" && cached.data.countedAt === counted.data.countedAt, cached);
  const memory = await reply<Memory>("/api/memory");
  check("/api/memory: the front door's own, with the session", memory.by === "rust" && memory.data.session?.model === "claude-m", memory);
  writeFileSync(DATABASE, ""); // no summary stands for it, so only the engine can say what is in it
  try {
    const lent = await reply<Memory>("/api/memory");
    check("/api/memory with a gate database is lent to the engine", lent.by === "typescript" && lent.data.session?.model === "claude-m", lent);
  } finally {
    rmSync(DATABASE, { force: true });
    rmSync(`${DATABASE}.wal`, { force: true });
  }
  const before = await reply<Meter>("/api/usage/limits");
  check("/api/usage/limits before a report", before.by === "rust" && before.data.providers.length === 0, before);
  const agent = readdirSync(root).filter((f) => f.startsWith("child-")).map((f) => JSON.parse(readFileSync(join(root, f), "utf8")) as Record<string, string>).find((e) => e.LUCID_USAGE_REPORT_URL)!;
  const sent = await fetch(agent.LUCID_USAGE_REPORT_URL!, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ provider: "anthropic", model: "claude-a", status: 200, headers: { "anthropic-ratelimit-unified-5h-utilization": "0.9", "anthropic-ratelimit-unified-status": "allowed" } }),
  });
  const taken = await sent.text();
  check("the agent's report is taken by the engine", sent.status === 200 && sent.headers.has("date") && taken.includes('"recorded":true'), taken);
  const after = await reply<Meter>("/api/usage/limits");
  check("and arrives in /api/usage/limits", after.by === "rust" && after.data.providers[0]?.provider === "anthropic" && JSON.stringify(after.data).includes('"percent":90'), after);
  const socket = JSON.parse(readFileSync(join(data, `lucid-front-door-${port}.json`), "utf8")).socket as string;
  const direct = await fetch("http://127.0.0.1/api/usage", { unix: socket, headers: { host: `127.0.0.1:${port}`, "x-lucid-token": UI } });
  check("the engine itself refuses the group", direct.status === 409 && (await direct.text()).includes('"not_owner"'));

  console.log("\na session written meanwhile, and one writer");
  session("b", ws, 100);
  await until("it in /api/usage", async () => (await reply<Usage>("/api/usage")).data.totals.tokens === 112);
  check("the session written meanwhile shows up", true);
  const rust = state();
  session("z", ws, 1, 1000);
  // Skill Studio reads the ledger in the engine: it parses the new transcripts and would save them.
  await until("the engine's own reader to see it", async () => (await reply<{ model: string }>("/api/skill-studio/analyze", "POST", {})).data.model === "claude-z");
  check("the engine's reader answers with the new session", true);
  check("and has written neither file", state() === rust);
  check("nor left a file of a write behind", !readdirSync(omps).some((f) => f.endsWith(".tmp")), readdirSync(omps));

  console.log("\nthe way to the TypeScript engine");
  forget("a");
  writeFileSync(owners, JSON.stringify({ usage: "typescript" }));
  door.stdin.write("owners\n");
  await door.stdin.flush();
  const back = await until("the engine to answer", async () => { const r = await reply<Usage>("/api/usage"); return r.by === "typescript" ? r : null; });
  check("it reads the ledger the front door wrote", back.data.totals.tokens === 113, back.data.totals);
  check("and writes it", readFileSync(ledger, "utf8").includes("claude-z"));
  const theirs = await reply<Activity>("/api/code-activity");
  check("it reads the counts of the front door", theirs.by === "typescript" && theirs.data.countedAt === counted.data.countedAt, theirs);
  const recounted = await reply<Activity>("/api/code-activity?count=1");
  check("and counts and writes them", recounted.by === "typescript" && readFileSync(activity, "utf8").includes(recounted.data.countedAt), recounted);

  console.log("\nand back");
  door.kill("SIGTERM");
  check("it ends well", (await door.exited) === 0);
  forget("b");
  door = await start();
  const again = await reply<Usage>("/api/usage");
  check("the front door reads the ledger the engine wrote", again.by === "rust" && again.data.totals.tokens === 113, again.data.totals);
  const counts = await reply<Activity>("/api/code-activity");
  check("and its counts", counts.by === "rust" && counts.data.countedAt === recounted.data.countedAt, counts);
  door.kill("SIGTERM");
  check("it ends well", (await door.exited) === 0);
  console.log("\nall passed");
} catch (e) {
  console.error(readFileSync(join(root, "log"), "utf8").slice(-4000));
  throw e;
} finally {
  door?.kill("SIGKILL");
  await door?.exited;
  rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
}
