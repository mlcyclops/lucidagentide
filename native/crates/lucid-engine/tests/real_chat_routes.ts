// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Every route outside of the group "chat" that changes the main agent or asks for its session, before the REAL engine
// (desktop/dev.ts): it must reach the program that owns the chat, whichever program owns the route. Three times: the
// chat is Rust's and the routes are as in the table of owners, the chat is Rust's and all of them are TypeScript's, and
// the chat is TypeScript's. Run by hand like real_chat.ts.

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { BUILTIN_SKILLS } from "../../../../desktop/shopping_skills.ts";
import { asKeyring, asPackage, check, lucid, REPO, until, withStore } from "./real_common.ts";

type Owner = "rust" | "typescript";
/** What the next message finds: a new agent with a new session, a new agent with the same session, a new session, the
 *  same of both. */
type After = "restart" | "keep" | "new" | "same";

const L = await lucid((root) => {
  asKeyring(root);
  const steps = join(root, "home", "steps.json");
  writeFileSync(steps, JSON.stringify({
    chat: true,
    models: { offered: ["p/one", "p/two"] },
    modes: { offered: ["default", "plan"] },
    commands: [{ name: "init", description: "Writes AGENTS.md" }],
    prompts: { hello: [{ chunk: "good day" }], "a long one": [{ chunk: "it begins" }, { hang: true }] },
  }));
  return `Object.assign(process.env, ${JSON.stringify({ FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: steps, FAKE_ACP_TRACE: join(root, "home", "trace") })});`;
});
asPackage(L.root);
const trace = join(L.home, "trace");
writeFileSync(trace, "");
interface Line { method?: string; side: boolean; pid: number; params?: { sessionId?: string; prompt?: { text?: string }[] } }
const main = (): Line[] => readFileSync(trace, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line) as Line).filter((l) => !l.side);

async function data<T>(method: string, path: string, body?: unknown): Promise<T> {
  const answer = await L.ask(method, path, body).then((r) => r.json()) as { ok: boolean; data: T };
  if (!answer.ok) throw new Error(`FAIL: ${method} ${path} ${JSON.stringify(answer)}`);
  return answer.data;
}
const open = async (): Promise<string | null> => (await data<{ sessionId: string | null }>("GET", "/api/session/busy")).sessionId;
async function hello(): Promise<Line> {
  const said = await (await L.ask("POST", "/api/chat", { text: "hello" })).text();
  check("  the agent answers", said.includes("good day") && !said.includes('"type":"error"'), said);
  return main().filter((l) => l.method === "session/prompt").at(-1)!;
}

interface Case { path: string; what?: string; body: object | (() => object | Promise<object>); after: After; prompt?: string; before?: () => unknown }
let account = "";
let server = "";
const other = join(L.home, "other");
mkdirSync(other, { recursive: true });
const cases: Case[] = [
  { path: "/api/mcp", body: { name: "Srv", transport: "http", url: "https://mcp.example/x", enabled: true }, after: "restart" },
  { path: "/api/mcp/toggle", before: async () => { server = (await data<{ id: string }[]>("GET", "/api/mcp"))[0]!.id; }, body: () => ({ id: server, enabled: false }), after: "restart" },
  { path: "/api/mcp/remove", body: () => ({ id: server }), after: "restart" },
  { path: "/api/agents", body: { name: "Far", url: "https://agent.example/x", enabled: true }, after: "restart" },
  { path: "/api/agents/toggle", before: async () => { server = (await data<{ id: string }[]>("GET", "/api/agents"))[0]!.id; }, body: () => ({ id: server, enabled: false }), after: "restart" },
  { path: "/api/agents/remove", body: () => ({ id: server }), after: "restart" },
  { path: "/api/codegraph/agent", body: { enabled: true }, after: "restart" },
  { path: "/api/dev", body: { enabled: true }, after: "restart" },
  { path: "/api/dev", what: "as it was", body: { enabled: true }, after: "same" },
  { path: "/api/per-call-model", body: { setting: "on" }, after: "restart" },
  { path: "/api/per-call-model", what: "as it was", body: { setting: "on" }, after: "same" },
  { path: "/api/judgment", body: { mode: "llm" }, after: "restart" },
  { path: "/api/judgment/bans/reset", what: "with nothing to forget", body: {}, after: "same" },
  { path: "/api/asksage", body: { baseUrl: "https://sage.example/v1" }, after: "restart" },
  { path: "/api/asksage", what: "a limit only", body: { limit: 5 }, after: "same" },
  { path: "/api/skills", body: { overrides: { [`builtin:${BUILTIN_SKILLS[0]}`]: false } }, after: "restart" },
  { path: "/api/skills", what: "back", body: { overrides: {} }, after: "restart" },
  { path: "/api/auth/key", body: { env: "GROQ_API_KEY", key: "sk-made-up-real-1111" }, after: "restart" },
  { path: "/api/accounts/add", body: { providerId: "anthropic", name: "Second", key: "sk-made-up-real-2222" }, after: "same" },
  { path: "/api/accounts/switch", before: async () => { account = (await data<Record<string, { id: string; name: string }[]>>("GET", "/api/accounts")).anthropic!.find((a) => a.name === "Second")!.id; }, body: () => ({ providerId: "anthropic", accountId: account }), after: "keep" },
  { path: "/api/accounts/remove", body: () => ({ providerId: "anthropic", accountId: account }), after: "keep" },
  { path: "/api/skill", body: { name: "tidy", prompt: "Keep it tidy." }, after: "same", prompt: "Keep it tidy." },
  { path: "/api/workspace", body: { path: other }, after: "restart" },
  { path: "/api/workspace", what: "back", body: { path: L.ws }, after: "restart" },
  { path: "/api/session/delete", body: async () => ({ id: await open() }), after: "new" },
];

/** What the other routes that reach the chat are for; those of the group "chat" have real_chat.ts. */
const ELSEWHERE: Record<string, string> = {
  "/api/security/mxc/prepare": "Windows only; restarts as the others here do",
  "/api/security/sandbox/mode": "Windows only; restarts as the others here do",
  "/api/asksage/persona": "needs the service; reaches the message as /api/skill does",
  ...Object.fromEntries(["memory", "explain", "subagents", "repo/context", "kgw/music", "viz/artifact", "image/edit", "ask-lucid", "buddy/suggest", "agent-talk", "fleet/review/send"]
    .map((r) => [`/api/${r}`, "asks for the open session as /api/recovery/state does, and no more"])),
};

/** The routes whose TypeScript handler changes the agent or asks which session is open. */
function reaching(): Set<string> {
  const found = new Set<string>();
  let route = "";
  for (const line of readFileSync(join(REPO, "desktop", "dev.ts"), "utf8").split("\n")) {
    const text = line.replace(/\/\/.*$/, "");
    route = text.match(/\bp === "(\/api\/[^"]+)"/)?.[1] ?? route;
    if (route && /\bbackend\.(restart|restartKeepingSession|newSession|loadSession|currentSessionId|switchBlocker|setPersona|setSkill)\(/.test(text)) found.add(route);
  }
  return found;
}

async function first(r: Response): Promise<void> {
  const reader = r.body!.getReader();
  const text = new TextDecoder();
  for (let said = ""; !said.includes("it begins");) {
    const { done, value } = await reader.read();
    if (done) throw new Error(`the turn ended: ${said}`);
    said += text.decode(value, { stream: true });
  }
  await reader.cancel();
}

/** A session of omp on disk, as the chat's agent would have written it. */
function onDisk(id: string): void {
  const folder = join(L.home, ".omp", "agent", "sessions", "-ws");
  mkdirSync(folder, { recursive: true });
  const at = new Date().toISOString();
  writeFileSync(join(folder, `${at.replaceAll(":", "-")}_${id}.jsonl`), [
    { type: "session", version: 3, id, timestamp: at, cwd: L.ws },
    { type: "message", id: "m1", parentId: null, timestamp: at, message: { role: "user", content: [{ type: "text", text: "hello" }], timestamp: Date.now() } },
  ].map((l) => `${JSON.stringify(l)}\n`).join(""));
}

async function scenario(): Promise<void> {
  // Which session is open, and that it works.
  await data("POST", "/api/newSession", {});
  await hello();
  const id = await open();
  check("a session is open", !!id);
  onDisk(id!);
  await first(await L.ask("POST", "/api/chat", { text: "a long one" }));
  interface Row { id: string; live?: { where: string; busy: boolean } }
  const row = async (path: string): Promise<Row | undefined> => { const a = await data<Row[] | { sessions?: Row[]; hits?: Row[] }>("GET", path); return (Array.isArray(a) ? a : a.sessions ?? a.hits ?? []).find((r) => r.id === id); };
  for (const path of ["/api/sessions", "/api/sessions/search?q=hello"]) {
    const live = (await row(path))?.live;
    check(`${path}: open in the chat, and at work`, live?.where === "main" && live.busy, live);
  }
  check("/api/recovery/state: the open session", (await data<{ currentSessionId: string }>("GET", "/api/recovery/state")).currentSessionId === id);
  await data("POST", "/api/session-mode", { mode: "search" });
  check("/api/session-mode: of the open session", JSON.stringify(await data("GET", `/api/session-mode?id=${id}`)).includes("search"));
  const skills = await L.ask("POST", "/api/skills", { overrides: { [`builtin:${BUILTIN_SKILLS[0]}`]: false } });
  check("/api/skills: not in a turn", skills.status === 409, skills.status);
  await data("POST", "/api/chat/cancel", {});
  await until("the turn to end", async () => (await data<{ busy: string | null }>("GET", "/api/session/busy")).busy === null);
  for (const c of cases) {
    const name = `${c.path}${c.what ? ` (${c.what})` : ""}`;
    // Ids begin again with each agent: one further on is not taken for the first of the next.
    await data("POST", "/api/newSession", {});
    const before = await hello();
    await c.before?.();
    const body = typeof c.body === "function" ? await c.body() : c.body;
    const from = main().length;
    await data("POST", c.path, body);
    const now = await hello();
    const since = main().slice(from).map((l) => l.method);
    const same = now.params?.sessionId === before.params?.sessionId;
    const after: After = now.pid === before.pid ? (since.includes("session/new") ? "new" : "same") : since.includes("session/load") || since.includes("session/resume") ? "keep" : "restart";
    check(`${name}: ${c.after}`, after === c.after && (after !== "keep" || same), { after, before, now, since });
    if (c.prompt) {
      check(`${name}: the message carries it`, now.params!.prompt!.some((p) => p.text?.includes(c.prompt!)), now);
      await data("POST", c.path, { clear: true });
    }
  }
}

await L.run(async () => {
  withStore(L.home);
  const settings = join(L.data, "gui.json");
  const fresh = JSON.stringify({ ...JSON.parse(readFileSync(settings, "utf8")), lastModel: "p/one" }); // who judges depends on it
  const here = readFileSync(import.meta.path, "utf8");
  const chat: string[] = JSON.parse(readFileSync(join(REPO, "docs", "parity", "engine-owners.json"), "utf8")).groups.find((g: { name: string }) => g.name === "chat").routes.map((r: string) => r.split(" ")[1]);
  const missing = [...reaching()].filter((r) => !chat.includes(r) && !here.includes(`"${r}"`) && !(r in ELSEWHERE));
  check("every route that reaches the chat is known here", missing.length === 0, missing);
  for (const [who, owners] of [
    ["the chat is Rust's", { chat: "rust" }],
    ["the chat is Rust's, the routes are TypeScript's", { chat: "rust", settings: "typescript", skills: "typescript", "sign-in": "typescript", workspace: "typescript", history: "typescript", incidents: "typescript" }],
    ["the chat is TypeScript's", { chat: "typescript" }],
  ] satisfies [string, Record<string, Owner>][]) {
    console.log(who);
    writeFileSync(settings, fresh); // each round changes all of it
    const door = await L.start(owners);
    await scenario();
    await L.stop(door);
  }
});
