// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "fleet" before the REAL engine (desktop/dev.ts): every lane route through the public port, once with the
// TypeScript engine owning the group and once with this program owning it, each on temporary folders of its own. Both
// must give the window the same answers. The agent is the house fake one and does what STEPS says for a prompt. Needs
// native/lucid-holder/target/release/lucid-holder. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_fleet.ts BINARY'

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { asPackage, check, lucid, until } from "./real_common.ts";

type Owner = "rust" | "typescript";

const call = (id: string, name: string, kind: string, rawInput: unknown) => [
  { update: { sessionUpdate: "tool_call", toolCallId: id, name, kind, title: name, status: "pending", rawInput } },
  { permission: { toolCallId: id, title: name, kind, rawInput } },
];
const STEPS = {
  chat: true,
  models: { offered: ["anthropic/fake-haiku", "anthropic/fake-1"] },
  prompts: {
    say: [{ chunk: "Hello " }, { chunk: "there." }],
    run: [...call("c1", "bash", "execute", { command: "npm install x" }), { chunk: "Installed." }],
    write: [...call("c2", "write", "edit", { path: "made.txt", content: "made\n" }), { chunk: "Written." }],
    wait: [{ chunk: "Working" }, { hang: true }],
    second: [{ chunk: "Second done." }],
    refuse: [{ error: "the model refused" }],
  },
};

interface Seen { what: string; status: number; body: unknown }
/** An answer of a goal route: the reply inside it. */
interface Replied { data?: { ok?: boolean } }
interface Lane { id: string; status: string; cwd: string; pendingApproval?: { id: string } }

/** Whether a line of a stream comes by the clock and not by what was asked. */
const byClock = (e: unknown): boolean => typeof e === "object" && e !== null && "type" in e && (e.type === "ping" || e.type === "health");

/** What a stream says. One that stays open (a watch) is read until it has said nothing for half a second. */
async function lines(r: Response, stays: boolean): Promise<unknown[]> {
  if (!stays) return (await r.text()).split("\n").filter(Boolean).map((l): unknown => JSON.parse(l)).filter((e) => !byClock(e));
  const reader = r.body!.getReader();
  const decoder = new TextDecoder();
  let text = "";
  for (;;) {
    const next = await Promise.race([reader.read(), Bun.sleep(500).then(() => null)]);
    if (!next || next.done) break;
    text += decoder.decode(next.value, { stream: true });
  }
  await reader.cancel();
  return text.split("\n").filter(Boolean).map((l): unknown => JSON.parse(l)).filter((e) => !byClock(e));
}

async function run(by: Owner): Promise<Seen[]> {
  const L = await lucid((root) => {
    // In the home folder, which the sandbox of a lane leaves open.
    const at = (name: string): string => join(root, "home", name);
    writeFileSync(at("steps.json"), JSON.stringify(STEPS));
    const env = { FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: at("steps.json"), FAKE_ACP_TRACE: at("trace"), FAKE_ACP_DIR: join(root, "home") };
    return `Object.assign(process.env, ${JSON.stringify(env)});`;
  });
  asPackage(L.root);
  // One date for both runs, so that both repositories have one commit id.
  const dated = { ...process.env, GIT_AUTHOR_DATE: "2026-01-02T03:04:05Z", GIT_COMMITTER_DATE: "2026-01-02T03:04:05Z" };
  const git = async (...args: string[]): Promise<void> => { await Bun.$`git -C ${L.ws} -c user.name=t -c user.email=t@t -c commit.gpgsign=false ${args}`.env(dated).quiet(); };
  await git("init", "-q", "-b", "main");
  writeFileSync(join(L.ws, "a.txt"), "one\n");
  await git("add", "-A");
  await git("commit", "-q", "-m", "init");

  const out: Seen[] = [];
  await L.run(async () => {
    // The groups that switch together (TOGETHER in tools/engine_owners.ts).
    const owners = { fleet: by, "fleet-goal": by, jobs: by };
    const door = await L.start(owners);
    /** An answer as the window reads it: JSON, or the lines of a stream without those that depend on the moment. */
    const read = async (what: string, response: Promise<Response>): Promise<unknown> => {
      // Its place is that of the request, not of the answer: "a turn that asks" and "allowed" end in either order.
      const at = out.push({ what, status: 0, body: null }) - 1;
      const r = await response;
      const kind = r.headers.get("content-type") ?? "";
      const body: unknown = kind.includes("ndjson") ? await lines(r, what.startsWith("watch") || what.startsWith("a watch"))
        : kind.includes("json") ? await r.json() : await r.text();
      check(`${what}: answered by ${by}`, r.headers.has("date") === (by === "typescript"), { status: r.status, body });
      out[at] = { what, status: r.status, body };
      return body;
    };
    const post = (what: string, route: string, body: unknown): Promise<unknown> => read(what, L.ask("POST", `/api/fleet/${route}`, body));
    const get = (what: string, route: string): Promise<unknown> => read(what, L.ask("GET", `/api/fleet/${route}`));
    const lanes = async (): Promise<Lane[]> => (await (await L.ask("GET", "/api/fleet/status")).json() as { data: { lanes: Lane[] } }).data.lanes;
    const lane = async (id: string): Promise<Lane | undefined> => (await lanes()).find((l) => l.id === id);
    const idle = (id: string) => until(`${id} at rest`, async () => { const l = await lane(id); return l && l.status !== "working" && l.status !== "starting" ? l : null; });
    const card = (id: string) => until(`the card of ${id}`, async () => (await lane(id))?.pendingApproval);
    const idOf = (answer: unknown): string => {
      const spawned = answer as { data?: { lane?: { id?: string } } }; // a spawn's answer; the id is checked
      const id = spawned.data?.lane?.id;
      if (!id) throw new Error(`FAIL: no lane ${JSON.stringify(answer)}`);
      return id;
    };

    await get("no lane yet", "status");
    await get("no transcript of nobody", "transcript?laneId=lane-00000000");
    await get("no review of nobody", "review?laneId=lane-00000000");
    await get("nothing blocks an update", "update-check");
    await get("nothing is promoted", "promoted");
    await post("a spawn in no folder", "spawn", { cwd: join(L.root, "nowhere") });
    for (const route of ["prompt", "retry", "drain", "watch", "queue", "queue/peek", "queue/move", "queue/take", "queue/remove", "review/send", "respawn", "answer", "cancel", "stop", "remove", "model", "promote"]) {
      await post(`${route} of nobody`, route, { laneId: "lane-00000000", text: "say", index: 0, from: 0, to: 0, askId: "x", allow: true, model: "anthropic/fake-1" });
      await post(`${route} of nothing`, route, {});
    }
    await post("demote of nothing", "demote", {});

    const one = idOf(await post("a lane", "spawn", { cwd: L.ws, name: "one" }));
    await idle(one);
    await get("one lane", "status");
    await post("a turn", "prompt", { laneId: one, text: "say" });
    await get("its transcript", `transcript?laneId=${one}`);
    await post("a watch at rest", "watch", { laneId: one });
    await post("the turn again", "retry", { laneId: one });
    await post("a turn the agent refuses", "prompt", { laneId: one, text: "refuse" });

    const asking = post("a turn that asks", "prompt", { laneId: one, text: "run" });
    const pending = await card(one);
    await get("the card", "status");
    // The "Needs you" inbox is the TypeScript engine's in both runs; under `rust` it reads what this program pushed.
    await until(`the card of a lane of ${by} in the inbox`, async () => {
      const feed = await (await L.ask("GET", "/api/attention?names=app")).json() as { data?: { items?: { lane_id: string }[] }; items?: { lane_id: string }[] };
      return (feed.data?.items ?? feed.items)?.some((i) => i.lane_id === one);
    });
    await post("a second prompt is staged", "prompt", { laneId: one, text: "second", stageId: "stage-0001" });
    await post("the same stage again", "prompt", { laneId: one, text: "second", stageId: "stage-0001" });
    await post("queued", "queue", { laneId: one, text: "say", stageId: "stage-0002" });
    await post("peek", "queue/peek", { laneId: one, index: 0 });
    await post("move", "queue/move", { laneId: one, index: 1, dir: -1 });
    await post("peek after the move", "queue/peek", { laneId: one, index: 0 });
    await post("no move past the front", "queue/move", { laneId: one, index: 0, dir: -1 });
    await post("take", "queue/take", { laneId: one, index: 0 });
    await post("remove from the queue", "queue/remove", { laneId: one, index: 0 });
    await post("no such scope", "answer", { laneId: one, askId: pending.id, allow: true, scope: "always" });
    await post("another question", "answer", { laneId: one, askId: "nothing", allow: true });
    await Bun.sleep(700); // a fresh card takes no allow
    await post("allowed", "answer", { laneId: one, askId: pending.id, allow: true });
    await asking;
    await idle(one);
    await post("the queue drains", "drain", { laneId: one });

    const denied = post("a turn that is denied", "prompt", { laneId: one, text: "run" });
    const second = await card(one);
    await post("denied", "answer", { laneId: one, askId: second.id, allow: false });
    await denied;

    const hanging = post("a turn that is cancelled", "prompt", { laneId: one, text: "wait" });
    await until("the turn", async () => (await lane(one))?.status === "working");
    await Bun.sleep(300);
    await post("a model during a turn", "model", { laneId: one, model: "anthropic/fake-1" });
    await post("respawn during a turn", "respawn", { laneId: one });
    await get("a turn blocks an update", "update-check");
    await post("remove of a busy lane", "remove", { laneId: one });
    await post("cancel", "cancel", { laneId: one });
    await hanging;
    await idle(one);

    await post("a model", "model", { laneId: one, model: "anthropic/fake-1" });
    await post("full auto on", "auto", { on: true });
    await get("full auto shows", "status");
    await post("full auto off", "auto", { on: false });
    await post("promote", "promote", { laneId: one });
    await get("one is promoted", "promoted");
    await post("demote", "demote", { laneId: one });
    await get("its review", `review?laneId=${one}`);

    const tree = idOf(await post("a lane in a worktree", "spawn", { cwd: L.ws, name: "two", worktree: true }));
    await idle(tree);
    const cwd = (await lane(tree))!.cwd;
    writeFileSync(join(cwd, "a.txt"), "one\ntwo\n");
    writeFileSync(join(cwd, "new.txt"), "new\n");
    await get("the review of changes", `review?laneId=${tree}`);
    // Answered by this program in both runs, with the folder of a lane that is the owner's of `fleet`.
    const link = await L.ask("POST", "/api/chat/file-link", { href: "new.txt", laneId: tree });
    const linked = await link.text();
    check(`a file link is read in the folder of a lane of ${by}`, link.status === 200 && linked.includes(JSON.stringify(join(cwd, "new.txt")).slice(1, -1)), { status: link.status, linked });
    const noted = post("notes are sent", "review/send", { laneId: tree, notes: [{ file: "a.txt", line: 2, text: "say" }] });
    await noted;
    await idle(tree);

    await post("stop", "stop", { laneId: one });
    await get("a stopped lane", "status");
    await post("a prompt to a stopped lane", "prompt", { laneId: one, text: "say" });
    await post("respawn", "respawn", { laneId: one });
    await idle(one);
    await post("a turn after respawn", "prompt", { laneId: one, text: "say" });

    await post("stop for an update", "stop-for-update", {});
    await get("after stop for update", "status");
    await post("commit the install", "commit-install", { on: true });
    await post("a spawn during an install", "spawn", { cwd: L.ws, name: "late" });
    await post("the install is off", "commit-install", { on: false });

    for (const l of await lanes()) await post(`remove ${l.status}`, "remove", { laneId: l.id, force: true });
    await get("no lane left", "status");
    await L.stop(door);

    // The engine is told to end, as `lucid job wake` tells the one it started: the whole program ends, and of the
    // lanes what the TypeScript engine ends of its own.
    const wake = { "x-lucid-client": "job-wake" };
    // "ask" stays with TypeScript here: its Ask Lucid reads the lanes and the goal from whoever has them.
    const started = await L.start({ ...owners, ask: "typescript" }, {}, { LUCID_ENGINE_WAKE_SPAWNED: "1" });
    const last = idOf(await (await L.ask("POST", "/api/fleet/spawn", { cwd: L.ws, name: "last" }, wake)).json());
    await until("the last lane", async () => (await (await L.ask("GET", "/api/fleet/status", undefined, wake)).json() as { data: { lanes: Lane[] } }).data.lanes.find((l) => l.id === last && l.status !== "starting" && l.status !== "working"));
    const set = await (await L.ask("POST", "/api/fleet/goal", { title: "Ship it", criteria: ["tests pass"], maxUsd: 1, maxHours: 1 }, wake)).json() as Replied;
    const added = await (await L.ask("POST", "/api/fleet/goal/task", { title: "Run it", prompt: "say", outputContract: "words", checks: ["read"], assignee: last }, wake)).json() as Replied;
    const seen = await (await L.ask("POST", "/api/ask-lucid", { text: "What is the goal?" }, wake)).json() as { data?: { seen?: { lanes?: number; tasks?: number } } };
    // The window reads the reply inside the answer: `{ ok, data: { ok, data | error } }`.
    check(`the goal and its task are answered with a reply by ${by}`, set.data?.ok === true && added.data?.ok === true, { set, added });
    check(`Ask Lucid reads the lane and the goal of ${by}`, seen.data?.seen?.lanes === 1 && seen.data.seen.tasks === 1, { set, added, seen });
    const answer = await (await L.ask("POST", "/api/engine/shutdown", undefined, wake)).json();
    const code = await Promise.race([started.exited, Bun.sleep(15_000).then(() => "it runs on")]);
    check(`told to end, the program ends: ${by}`, code === 0, { code, answer });
    await Bun.sleep(1000); // what was asked to stop has stopped
    const left = (await Bun.$`ps -eo pid=,args=`.text()).split("\n").filter((l) => l.includes(L.root));
    const kinds = left.map((l) => (l.includes("lucid-holder") ? "holder" : l.includes("cli.js") || l.includes("/omp") ? "agent" : l)).sort();
    for (const l of left) try { process.kill(Number.parseInt(l, 10), "SIGKILL"); } catch { /* gone by now */ }
    out.push({ what: "what runs on after the end", status: 0, body: [answer, kinds] });
    console.log(`  left running: ${JSON.stringify(kinds)}`);
  });
  return same(out, L.root);
}

/** What the two differ in on purpose, made one before they are compared (native/crates/lucid-features/PORTING.md):
 *  the Rust card shows what runs where the TypeScript one names the tool, and TypeScript answers the removal of a lane
 *  with an `ended` that is a promise, empty on the wire. */
function onPurpose(key: string, value: unknown): unknown {
  if (key === "ended" && JSON.stringify(value) === "{}") return undefined;
  if (typeof value === "object" && value !== null && "id" in value && "summary" in value && "kind" in value) {
    return { ...value, id: "ASK", summary: "CARD", kind: "KIND" };
  }
  return value;
}

/** The TypeScript engine reads a lane's repository behind the request, so the first views of a new lane may not have
 *  it yet; the Rust one reads it for the request. Only in these looks is it left out. */
const FIRST_LOOKS = new Set(["a lane", "one lane", "a lane in a worktree"]);
const early = (looks: Seen[]): Seen[] =>
  looks.map((look) =>
    FIRST_LOOKS.has(look.what)
      ? (JSON.parse(JSON.stringify(look, (key, value: unknown) => (key === "repo" && typeof value === "object" && value !== null && "source" in value ? undefined : value))) as Seen)
      : look);

/** What differs between two runs by chance gets one name: folders, ids, suffixes, commits and times. */
function same(seen: Seen[], root: string): Seen[] {
  const names = new Map<string, string>();
  const named = (kind: string, found: string): string => {
    const known = names.get(found) ?? `${kind}${names.size}`;
    names.set(found, known);
    return known;
  };
  // A reading of the machine is a number where there is one.
  let text = JSON.stringify(early(seen), (key, value: unknown) =>
    typeof value === "number" && (/(Ms|At|Since|Pct)$|^(at|ts|since|elapsed|age|uptime)$/.test(key) || value > 1e11) ? 0 : onPurpose(key, value));
  text = text.replaceAll(root, "ROOT")
    .replace(/lane-(?!00000000)[0-9a-f]{8}/g, (m) => named("LANE", m))
    .replace(/\b[0-9a-f]{40}\b/g, (m) => named("COMMIT", m))
    .replace(/(\/two-|lucid\/two-|"two-)[0-9a-f]{6}\b/g, "$1HEX")
    .replace(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g, (m) => named("UUID", m));
  return JSON.parse(text) as Seen[];
}

/** Where `a` and `b` are not the same, by path. */
function apart(a: unknown, b: unknown, path: string): string[] {
  if (JSON.stringify(a) === JSON.stringify(b)) return [];
  if (typeof a !== "object" || typeof b !== "object" || !a || !b) return [`${path}: ${JSON.stringify(a)?.slice(0, 200)} | ${JSON.stringify(b)?.slice(0, 200)}`];
  const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
  return [...keys].flatMap((k) => apart(Reflect.get(a, k), Reflect.get(b, k), `${path}.${k}`));
}

const before = await run("typescript");
const after = await run("rust");
let differ = 0;
for (let i = 0; i < Math.max(before.length, after.length); i++) {
  const found = apart(before[i], after[i], before[i]?.what ?? after[i]?.what ?? "");
  if (found.length === 0) continue;
  differ++;
  console.log(`DIFFERS ${found.join("\n  ")}`);
}
console.log(`\n${before.length} requests, ${differ} answered differently (typescript | rust)`);
process.exit(differ ? 1 : 0);
