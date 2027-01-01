// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "browser" before the REAL engine (desktop/dev.ts): the same tool calls, with a stand-in for the window
// that takes the commands and answers them, once with the TypeScript engine owning the routes and once with this
// program owning them. Both must say the same to the agent and to the window. The agent's token and a lane's channel
// come from the environment the engine really starts its agents with. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_browser.ts BINARY'

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { CHANNEL_ENV, engineFetch } from "../../../../harness/omp/engine_channel.ts";
import { asPackage, check, lucid, until, type Door } from "./real_common.ts";

type Owner = "rust" | "typescript";
type Json = Record<string, unknown>;
const L = await lucid((root) => `process.getBuiltinModule("node:fs").appendFileSync(${JSON.stringify(join(root, "starts"))}, JSON.stringify(process.env) + "\\n");`);
asPackage(L.root);

const PNG = "data:image/png;base64,iVBORw0KGgo=";
const PAGE = {
  url: "https://example.com/", title: "Example", w: 800, h: 600, text: "Hello", scroll: { y: 0, height: 600 },
  actions: [{ id: "a1", kind: "click", label: "More", node: 1 }, { id: "a2", kind: "fill", label: "Search", node: 2 }],
  marker: "m", page_key: "k", guards: {}, omitted_actions: 0, fingerprint: "f".repeat(64),
};

/** Every start of an agent so far, as its environment. */
const starts = (): Record<string, string>[] => {
  try { return readFileSync(join(L.root, "starts"), "utf8").trim().split("\n").map((l) => JSON.parse(l) as Record<string, string>); } catch { return []; }
};

/** A request with the UI token, as the window sends it, and what came back. */
async function ui(method: string, path: string, body?: unknown): Promise<Json> {
  const r = await L.ask(method, path, body);
  return { status: r.status, by: r.headers.has("date") ? "typescript" : "rust", ...(await r.json() as Json) };
}

/** What the window takes until it has a command. */
const takes = (): Promise<Json[]> => until("a command for the window", async () => {
  const got = await ui("GET", "/api/browser/commands");
  const { commands } = got.data as { commands: Json[] }; // the route's own answer
  return commands.length ? commands : null;
});

async function run(by: Owner): Promise<[string, unknown][]> {
  const door: Door = await L.start({ browser: by });
  const before = starts().length;
  await L.ask("POST", "/api/chat", { text: "hello" }).then((r) => r.text());
  const url = await until("the agent's environment", async () => starts().slice(before).map((e) => e.LUCID_BROWSER_URL).find(Boolean));
  const seen: [string, unknown][] = [];
  const note = (what: string, value: unknown): void => { seen.push([what, value]); };

  /** A tool call as browser_extension.ts makes it. */
  const tool = async (path: string, body: unknown = {}): Promise<Json> => {
    const u = new URL(url);
    u.pathname += path;
    const r = await fetch(u, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body), signal: AbortSignal.timeout(60_000) });
    const by_ = r.headers.has("date") ? "typescript" : "rust";
    check(`a tool's ${path} is answered by ${by}`, by_ === by, { status: r.status, by: by_ });
    return { status: r.status, ...(await r.json() as Json) };
  };
  /** A tool call the window answers with `result`: what the window got and what the tool got. */
  const through = async (what: string, path: string, body: unknown, result: Json): Promise<void> => {
    const answer = tool(path, body);
    const commands = await takes();
    for (const c of commands) await ui("POST", "/api/browser/result", { id: c.id, ...result });
    note(what, { commands, answer: await answer });
  };

  note("a scroll with no window", await tool("/scroll", { dy: 5 }));
  note("an address that is none", await tool("/open", { url: "ftp://example.com/" }));
  await through("open", "/open", { url: " https://example.com/ " }, { ok: true, title: "Example", url: "https://example.com/" });
  const status = await ui("GET", "/api/browser/status");
  note("the status", status.data);
  const processes = await ui("GET", "/api/processes");
  const listed = JSON.stringify(processes).includes("Agent browser: Example");
  check(`the list of processes has the window (${by})`, listed, processes);
  await through("a picture", "/capture", {}, { ok: true, png: PNG, title: "Example 2" });
  note("the newest picture", (await ui("GET", "/api/browser/shot")).data);
  await through("a long scroll", "/scroll", { dy: 50_000 }, { ok: true, title: "Example" });
  note("a click nowhere", await tool("/click", { x: -1, y: 2 }));
  await through("a click", "/click", { x: 10.5, y: 2, button: "right" }, { ok: true, title: "Example", url: "https://example.com/" });
  note("nothing to type", await tool("/type", {}));
  await through("typing", "/type", { text: "abc", pressEnter: true }, { ok: true, title: "Example" });
  note("a drag nowhere", await tool("/drag", { x: 1, y: 2, toX: "a" }));
  await through("a drag", "/drag", { x: 1, y: 2, toX: 3, toY: 4 }, { ok: false, error: "no window there" });
  note("keys that are none", await tool("/keys", { keys: "Bogus+Nothing" }));
  await through("keys", "/keys", { keys: "Control+a" }, { ok: true });
  await through("a snapshot", "/snapshot", {}, { ok: true, page: PAGE, title: "Example", url: "https://example.com/" });
  await through("a page with no fingerprint", "/snapshot", {}, { ok: true, page: { ...PAGE, fingerprint: 1 } });
  note("no action", await tool("/act", { action: {}, fresh: {} }));
  note("no freshness", await tool("/act", { action: PAGE.actions[0] }));
  note("a fill with no text", await tool("/act", { action: PAGE.actions[1], fresh: {} }));
  note("text for a click", await tool("/act", { action: PAGE.actions[0], fresh: {}, text: "x" }));
  await through("a fill", "/act", { action: PAGE.actions[1], fresh: { marker: "m" }, text: "q" }, { ok: true, title: "Example" });
  await through("a stale click", "/act", { action: PAGE.actions[0], fresh: { page_key: "k", guard: null } }, { ok: false, stale: true, error: "the page changed" });

  // The window is busy with something else and takes nothing for longer than the route waits.
  note("a close of a busy window", await tool("/close"));
  note("the close still waits for the window", (await takes()).map((c) => c.op));
  note("a second close", await tool("/close"));
  note("a scroll after it", await tool("/scroll", {}));

  await through("open again", "/open", { url: "http://127.0.0.1:1/" }, { ok: true });
  const waiting = tool("/capture");
  await takes();
  note("the user's X", await ui("POST", "/api/browser/status", { active: false, closedByUser: true }));
  note("the command that waited", await waiting);
  note("a scroll after the X", await tool("/scroll", {}));

  for (const [what, path, token] of [["no token", "/open", ""], ["a wrong token", "/open", "0".repeat(64)], ["the agent's token on the window's route", "/commands", new URL(url).searchParams.get("t")!]] as const) {
    const u = new URL(url);
    u.pathname += path;
    u.searchParams.set("t", token);
    const r = await fetch(u, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ url: "https://example.com/" }), signal: AbortSignal.timeout(60_000) });
    await r.arrayBuffer();
    check(`${what} is refused`, r.status === 403 || r.status === 401, r.status);
  }

  // A lane calls on its channel: engineFetch proves the answer itself, or throws.
  const lane = await ui("POST", "/api/fleet/spawn", { name: "lane", cwd: L.ws });
  const key = await until("the lane's channel", async () => starts().slice(before).find((e) => e[CHANNEL_ENV])).catch(() => null);
  if (key) {
    const u = new URL(url);
    u.pathname += "/shot";
    const r = await engineFetch(u.toString(), { method: "POST", headers: { "content-type": "application/json" }, body: "{}", signal: AbortSignal.timeout(60_000) }, key);
    check(`a lane's answer comes with its proof (${by})`, r.status === 200, r.status);
    note("a lane's call, proven", { status: r.status, body: await r.json() });
    const forged = await engineFetch(u.toString(), { method: "POST", body: "{}", signal: AbortSignal.timeout(60_000) }, { ...key, [CHANNEL_ENV]: "0".repeat(64) }).then((x) => x.status, (e: Error) => e.name);
    note("a lane nobody knows", forged);
  } else console.log(`  --  no lane with a channel on this computer: ${JSON.stringify(lane)}`);

  await L.stop(door);
  return seen;
}

await L.run(async () => {
  const before = await run("typescript");
  const after = await run("rust");
  check("as many answers", before.length === after.length, [before.length, after.length]);
  for (const [i, was] of before.entries()) {
    // When a window opened is not the same twice.
    // The order of keys is not part of an answer.
    const [a, b] = [was, after[i]].map((seen) => JSON.stringify(seen, (k, v: unknown) => k === "startedAt" ? 0 : k === "by" ? "" :
      v && typeof v === "object" && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort(([x], [y]) => x.localeCompare(y))) : v));
    check(`${was[0]}: the same`, a === b, { typescript: a, rust: b });
  }
});
