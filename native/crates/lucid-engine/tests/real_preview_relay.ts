// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "preview-relay" before the REAL engine (desktop/dev.ts): the same tool calls, with a stand-in for the
// window that takes the commands and answers them, once with the TypeScript engine owning the routes and once with
// this program owning them. Both must say the same to the agent and to the window. The agent's token and a lane's
// channel come from the environment the engine really starts its agents with. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_preview_relay.ts BINARY'

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { CHANNEL_ENV, engineFetch } from "../../../../harness/omp/engine_channel.ts";
import { asPackage, check, lucid, until, type Door } from "./real_common.ts";

type Owner = "rust" | "typescript";
type Json = Record<string, unknown>;
const L = await lucid((root) => `process.getBuiltinModule("node:fs").appendFileSync(${JSON.stringify(join(root, "starts"))}, JSON.stringify(process.env) + "\\n");`);
asPackage(L.root);

const PNG = "data:image/png;base64,iVBORw0KGgo=";
/** Every start of an agent so far, as its environment. */
const starts = (): Record<string, string>[] => {
  try { return readFileSync(join(L.root, "starts"), "utf8").trim().split("\n").map((l) => JSON.parse(l) as Record<string, string>); } catch { return []; }
};

async function run(by: Owner): Promise<[string, unknown][]> {
  const door: Door = await L.start({ "preview-relay": by });
  const before = starts().length;
  await L.ask("POST", "/api/chat", { text: "hello" }).then((r) => r.text());
  const env = await until("the agent's environment", async () => starts().slice(before).find((e) => e.LUCID_PREVIEW_INSPECT_URL));
  const seen: [string, unknown][] = [];
  const note = (what: string, value: unknown): void => { seen.push([what, value]); };

  const answered = (r: Response): void => {
    const by_ = r.headers.has("date") ? "typescript" : "rust";
    check(`answered by ${by}`, by_ === by, { status: r.status, url: r.url });
  };
  /** A tool call as preview_extension.ts makes it: a GET of the agent's URL with the command in the query. */
  const tool = async (variable: string, query: Record<string, string> = {}): Promise<Json> => {
    const url = new URL(env[variable]!);
    for (const [k, v] of Object.entries(query)) url.searchParams.set(k, v);
    const r = await fetch(url, { signal: AbortSignal.timeout(60_000) });
    answered(r);
    return { status: r.status, ...(await r.json() as Json) };
  };
  /** A request of the window. */
  const ui = async (method: string, path: string, body?: unknown): Promise<Json> => {
    const r = await L.ask(method, path, body);
    answered(r);
    return { status: r.status, ...(await r.json() as Json) };
  };
  const takes = (): Promise<{ id: string; command: Json }> => until("a command for the window", async () => {
    const { data } = await ui("GET", "/api/preview/inspect/next") as { data: { id?: string; command: Json; none?: boolean } }; // the route's own answer
    return data.id ? { id: data.id, command: data.command } : null;
  });
  const through = async (what: string, call: Promise<Json>, result: unknown): Promise<void> => {
    const command = await takes();
    const posted = await ui("POST", "/api/preview/inspect/result", { id: command.id, ...(result === undefined ? {} : { result }) });
    note(what, { command, posted, answer: await call });
  };

  note("nothing queued", await ui("GET", "/api/preview/inspect/next"));
  await through("a read", tool("LUCID_PREVIEW_INSPECT_URL", { selector: "#a b+c", what: "text" }), { text: "Hello" });
  await through("a read of the page", tool("LUCID_PREVIEW_INSPECT_URL"), null);
  await through("a long action", tool("LUCID_PREVIEW_ACT_URL", { action: "type", selector: "input", value: "v".repeat(2100) }), { ok: true });
  await through("an answer with no result", tool("LUCID_PREVIEW_ACT_URL", { action: "click", selector: "x" }), undefined);
  note("an answer nobody waits for", await ui("POST", "/api/preview/inspect/result", { id: "insp_99", result: 1 }));
  note("no window answers", await tool("LUCID_PREVIEW_INSPECT_URL", { what: "text" }));
  note("what waited too long is gone", await ui("GET", "/api/preview/inspect/next"));

  note("no picture yet", await tool("LUCID_PREVIEW_SHOT_URL"));
  note("a picture that is none", await ui("POST", "/api/preview/shot-cache", { png: "data:text/plain,x" }));
  note("a picture", await ui("POST", "/api/preview/shot-cache", { png: PNG }));
  note("a second that is none keeps it", await ui("POST", "/api/preview/shot-cache", { png: 5 }));
  note("the newest picture", await tool("LUCID_PREVIEW_SHOT_URL"));

  for (const [what, path, token] of [["no token", "/api/preview/shot", ""], ["a wrong token", "/api/preview/inspect", "0".repeat(64)], ["the agent's token on the window's route", "/api/preview/inspect/next", new URL(env.LUCID_PREVIEW_SHOT_URL!).searchParams.get("t")!]] as const) {
    const r = await fetch(`http://127.0.0.1:${L.port}${path}?t=${token}`, { signal: AbortSignal.timeout(60_000) });
    await r.arrayBuffer();
    check(`${what} is refused`, r.status === 403 || r.status === 401, r.status);
  }

  // A lane calls on its channel: engineFetch proves the answer itself, or throws.
  await L.ask("POST", "/api/fleet/spawn", { name: "lane", cwd: L.ws }).then((r) => r.arrayBuffer());
  const key = await until("the lane's channel", async () => starts().slice(before).find((e) => e[CHANNEL_ENV])).catch(() => null);
  if (key) {
    const r = await engineFetch(env.LUCID_PREVIEW_SHOT_URL!, { signal: AbortSignal.timeout(60_000) }, key);
    check(`a lane's answer comes with its proof (${by})`, r.status === 200, r.status);
    note("a lane's call, proven", await r.json());
  } else console.log("  --  no lane with a channel on this computer");

  await L.stop(door);
  return seen;
}

await L.run(async () => {
  const before = await run("typescript");
  const after = await run("rust");
  check("as many answers", before.length === after.length, [before.length, after.length]);
  for (const [i, was] of before.entries()) {
    // The order of keys is not part of an answer.
    const [a, b] = [was, after[i]].map((seen) => JSON.stringify(seen, (_k, v: unknown) =>
      v && typeof v === "object" && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort(([x], [y]) => x.localeCompare(y))) : v));
    check(`${was[0]}: the same`, a === b, { typescript: a, rust: b });
  }
});
