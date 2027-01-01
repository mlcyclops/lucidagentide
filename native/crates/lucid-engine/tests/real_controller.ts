// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "controller" before the REAL engine (desktop/dev.ts): every route through the public port, once with the
// TypeScript engine owning the group and once with this program owning it, each on temporary folders of its own. Both
// must answer a controller and a person the same. Then one lane with a question open while the owner changes, there and
// back. The agent is the house fake one. The part with the change of owner needs lucid-holder: LUCID_TEST_HOLDER (which
// tools/live_tests.ts sets), or native/lucid-holder/target/release/lucid-holder. Run by hand:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_controller.ts BINARY'

import { generateKeyPairSync, randomBytes, sign, type KeyObject } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { canonical } from "../../../../desktop/controller/remote_policy.ts";
import { asPackage, check, lucid, REPO, until, WINDOWS } from "./real_common.ts";

type Owner = "rust" | "typescript";
const groups = (by: Owner) => ({ fleet: by, "fleet-goal": by, jobs: by, controller: by });

const announced = (toolCallId: string) => ({ update: { sessionUpdate: "tool_call", toolCallId, name: "edit", title: "edit a.txt", kind: "edit", status: "pending", rawInput: { path: "a.txt" } } });

const STEPS = {
  chat: true,
  models: { offered: ["anthropic/fake-haiku", "anthropic/fake-1"] },
  prompts: {
    say: [{ chunk: "Hello " }, { chunk: "there." }],
    server: [{ permission: { name: "mcp__notes__add", kind: "other", rawInput: { text: "a" } } }, { chunk: "Noted." }],
    // What omp asks for an edit that moves or deletes: no kind of its own, the targets in `locations`.
    moves: [announced("m1"), { permission: { toolCallId: "m1", title: "Move a.txt", rawInput: { path: "a.txt" }, locations: [{ path: "a.txt" }, { path: "/srv/elsewhere/x" }] } }],
    removes: [announced("d1"), { permission: { toolCallId: "d1", title: "Delete a.txt", rawInput: { path: "a.txt" }, locations: [{ path: "a.txt" }] } }],
    reads: [{ permission: { title: "Read notes.txt", kind: "read", rawInput: { path: "notes.txt" }, locations: [{ path: "/srv/elsewhere/y" }] } }],
  },
};

// The add-on's signed identity format, as in desktop/controller/remote_approval.test.ts.
interface Node { priv: KeyObject; spki: string; id: string }
const b64u = (b: Buffer): string => b.toString("base64url");
function key(): Node {
  const { privateKey, publicKey } = generateKeyPairSync("ec", { namedCurve: "prime256v1" });
  const der = publicKey.export({ type: "spki", format: "der" });
  return { priv: privateKey, spki: b64u(der), id: `n_${new Bun.CryptoHasher("sha256").update(der).digest("hex").slice(0, 32)}` };
}
const compact = (payload: object, priv: KeyObject): string => { const body = Buffer.from(canonical(payload)); return `${b64u(body)}.${b64u(sign("sha256", body, priv))}`; };
const now = (): number => Math.floor(Date.now() / 1000);
const root = key();
const hub = key();
const spoke = key();
const certOf = (node: Node, role: string, scopes: string[], more: object = {}): string =>
  compact({ v: 1, typ: "lucid-node-cert", serial: randomBytes(16).toString("hex"), root: root.id, node: node.id, role, label: `test ${role}`, spki: node.spki, scopes, iat: now() - 10, exp: now() + 3600, ...more }, root.priv);
const decisionFor = (lane: string, ask: Ask, allow: boolean, signer = hub): Record<string, unknown> => ({
  laneId: lane, askId: ask.id, cert: certOf(hub, "hub", ["approve"]), spokeCert: certOf(spoke, "spoke", [], { classification: "shareable" }),
  decision: compact({ v: 1, typ: "lucid-approval", lane, ask: ask.id, digest: ask.digest, allow, approver: hub.id, crl: 0, iat: now(), exp: now() + 600 }, signer.priv),
});

interface Ask { id: string; digest: string }
/** What the checks read of an answer; each one that matters is compared between the two programs as a whole. */
interface Answer {
  data?: { token?: string; lane?: { id: string }; ask?: Ask | null; running?: boolean; lanes?: { id: string; interrupted?: boolean }[]; turns?: { text: string }[] };
}
interface Seen { what: string; status: number; body: unknown }

async function engine() {
  const L = await lucid((at) => {
    // In the home folder, which the sandbox of a lane leaves open.
    const inHome = join(at, "home");
    writeFileSync(join(inHome, "steps.json"), JSON.stringify(STEPS));
    const env = { FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: join(inHome, "steps.json"), FAKE_ACP_TRACE: join(inHome, "trace"), FAKE_ACP_DIR: inHome };
    return `Object.assign(process.env, ${JSON.stringify(env)});`;
  });
  asPackage(L.root);
  const dated = { ...process.env, GIT_AUTHOR_DATE: "2026-01-02T03:04:05Z", GIT_COMMITTER_DATE: "2026-01-02T03:04:05Z" };
  const git = async (...args: string[]): Promise<void> => { await Bun.$`git -C ${L.ws} -c user.name=t -c user.email=t@t -c commit.gpgsign=false ${args}`.env(dated).quiet(); };
  await git("init", "-q", "-b", "main");
  writeFileSync(join(L.ws, "a.txt"), "one\n");
  await git("add", "-A");
  await git("commit", "-q", "-m", "init");
  return L;
}

/** The answers of a controller's and a person's requests; `token` null: the UI's. */
function caller(L: Awaited<ReturnType<typeof engine>>, out: Seen[], by: () => Owner) {
  const ask = async (what: string, method: string, route: string, token: string | null, body?: unknown): Promise<{ status: number; data: Answer }> => {
    const r = await L.ask(method, `/api/controller/${route}`, body, token === null ? {} : { "x-lucid-token": token });
    const text = await r.text();
    const data = ((r.headers.get("content-type") ?? "").includes("json") ? JSON.parse(text) : text) as Answer; // the engine's answer
    // A refusal at the door is not a route's answer: either program's door may give it.
    if (r.status !== 403 || typeof data === "object") check(`${what}: answered by ${by()}`, r.headers.has("date") === (by() === "typescript"), { status: r.status, data });
    out.push({ what, status: r.status, body: route.startsWith("schema") && r.status === 200 ? text.length : data });
    return { status: r.status, data };
  };
  /** Looks without writing it down. */
  const look = async (route: string, token: string): Promise<Answer> => (await (await L.ask("GET", `/api/controller/${route}`, undefined, { "x-lucid-token": token })).json()) as Answer; // the engine's answer
  const parked = (lane: string, token: string): Promise<Ask> => until(`the ask of ${lane}`, async () => (await look(`ask?laneId=${lane}`, token))?.data?.ask);
  const atRest = (lane: string, token: string) => until(`${lane} at rest`, async () => (await look(`status?laneId=${lane}`, token))?.data?.running === false);
  return { ask, look, parked, atRest };
}

async function run(by: Owner): Promise<Seen[]> {
  const L = await engine();
  const out: Seen[] = [];
  await L.run(async () => {
    const door = await L.start(groups(by));
    const { ask, parked, atRest } = caller(L, out, () => by);

    await ask("unpair nobody", "POST", "unpair", null, { name: "nobody" });
    await ask("the description", "GET", "schema", null);
    await ask("the description with a query", "GET", "schema?a=1", null);
    await ask("the description for a stranger", "GET", "schema", "nope");
    for (const route of ["lanes", "spawn", "prompt", "status", "result", "cancel", "close", "ask", "decide", "deny"]) {
      await ask(`${route} with the UI token`, "POST", route, null, {});
      await ask(`${route} with no token`, "POST", route, "", {});
      await ask(`${route} with a made-up token`, "POST", route, `lucidctl_${"0".repeat(16)}_${"a".repeat(43)}`, {});
    }
    await ask("pair with a made-up token", "POST", "pair", "nope", { name: "x", workspace: L.ws });
    const bad: [string, Record<string, unknown>][] = [
      ["no name", { workspace: L.ws }], ["a bad name", { name: "-x", workspace: L.ws }], ["an extra key", { name: "x", workspace: L.ws, admin: "1" }],
      ["a number", { name: "x", workspace: L.ws, maxLanes: 2 }], ["too many lanes", { name: "x", workspace: L.ws, maxLanes: "9" }],
      ["no folder", { name: "x", workspace: join(L.root, "nowhere") }], ["a relative folder", { name: "x", workspace: "ws" }],
      ["a bad root", { name: "x", workspace: L.ws, approverRoot: "abc" }], ["hours without a root", { name: "x", workspace: L.ws, approvalHours: "2" }],
      ["too many hours", { name: "x", workspace: L.ws, approverRoot: root.spki, approvalHours: "25" }], ["a bad spoke", { name: "x", workspace: L.ws, spokeNode: "n_1" }],
    ];
    for (const [what, body] of bad) await ask(`pair: ${what}`, "POST", "pair", null, body);
    const paired = await ask("pair a remote controller", "POST", "pair", null, { name: "p", workspace: L.ws, approverRoot: root.spki, spokeNode: spoke.id });
    const p: string = paired.data.data!.token!;
    await ask("pair the same name", "POST", "pair", null, { name: "p", workspace: L.ws });
    const q: string = (await ask("pair a plain one", "POST", "pair", null, { name: "q", workspace: L.ws, maxLanes: "1" })).data.data!.token!;

    await ask("no lanes yet", "GET", "lanes", p);
    await ask("lanes with a query", "GET", "lanes?a=1", p);
    await ask("no such route", "GET", "nothing", p);
    await ask("spawn: a folder of its own choosing", "POST", "spawn", p, { cwd: "/" });
    await ask("spawn: no model id", "POST", "spawn", p, { model: "fake" });
    const mine: string = (await ask("spawn a remote lane", "POST", "spawn", p, { name: "one" })).data.data!.lane!.id;
    const theirs: string = (await ask("spawn the other's lane", "POST", "spawn", q, {})).data.data!.lane!.id;
    await ask("one lane too many", "POST", "spawn", q, {});
    for (const route of ["status", "result", "ask"]) await ask(`${route} of another's lane`, "GET", `${route}?laneId=${mine}`, q);
    for (const route of ["cancel", "close", "prompt", "deny"]) await ask(`${route} of another's lane`, "POST", route, q, route === "prompt" ? { laneId: mine, text: "say" } : route === "deny" ? { laneId: mine, askId: "x" } : { laneId: mine });

    await ask("a turn that asks", "POST", "prompt", p, { laneId: mine, text: "server" });
    const first = await parked(mine, p);
    await ask("the ask", "GET", `ask?laneId=${mine}`, p);
    await ask("another prompt while it waits", "POST", "prompt", p, { laneId: mine, text: "say" });
    await ask("the lane while it waits", "GET", `status?laneId=${mine}`, p);
    await ask("a decision for no ask", "POST", "decide", p, { ...decisionFor(mine, first, true), askId: "x" });
    await ask("a decision nobody signed", "POST", "decide", p, { laneId: mine, askId: first.id, decision: "a.b", cert: "c.d" });
    await ask("a decision signed by another", "POST", "decide", p, decisionFor(mine, first, true, key()));
    await ask("a decision for the plain pairing", "POST", "decide", q, { laneId: theirs, askId: first.id, decision: "a.b", cert: "c.d" });
    await ask("allowed", "POST", "decide", p, decisionFor(mine, first, true));
    await ask("allowed again", "POST", "decide", p, decisionFor(mine, first, true));
    await atRest(mine, p);
    await ask("its result", "GET", `result?laneId=${mine}`, p);
    await ask("no result that far", "GET", `result?laneId=${mine}&since=50`, p);
    await ask("a bad since", "GET", `result?laneId=${mine}&since=x`, p);

    await ask("a second ask", "POST", "prompt", p, { laneId: mine, text: "server" });
    const second = await parked(mine, p);
    await ask("denied", "POST", "deny", p, { laneId: mine, askId: second.id });
    await ask("denied again", "POST", "deny", p, { laneId: mine, askId: second.id });
    await atRest(mine, p);
    await ask("cancel at rest", "POST", "cancel", p, { laneId: mine });

    // The request itself is classified, whatever the call was announced as.
    for (const text of ["moves", "removes", "reads"]) {
      await ask(`a turn that ${text}`, "POST", "prompt", p, { laneId: mine, text });
      const waiting = await parked(mine, p);
      await ask(`the ask when it ${text}`, "GET", `ask?laneId=${mine}`, p);
      await ask(`denied when it ${text}`, "POST", "deny", p, { laneId: mine, askId: waiting.id });
      await atRest(mine, p);
    }

    await ask("a third ask", "POST", "prompt", p, { laneId: mine, text: "server" });
    await parked(mine, p);
    await ask("closed while it waits", "POST", "close", p, { laneId: mine });
    await ask("closed already", "POST", "close", p, { laneId: mine });

    await ask("a turn of the plain one", "POST", "prompt", q, { laneId: theirs, text: "say" });
    await atRest(theirs, q);
    const dismissed = await L.ask("POST", "/api/fleet/remove", { laneId: theirs, force: true });
    out.push({ what: "a person dismisses it", status: dismissed.status, body: (await dismissed.json() as { ok: boolean }).ok });
    await ask("its controller sees it no more", "GET", "lanes", q);
    await ask("unpair", "POST", "unpair", null, { name: "q" });
    await ask("after the unpair", "GET", "lanes", q);

    const events = readFileSync(join(L.home, ".omp", "lucid-events.ndjson"), "utf8").split("\n").filter(Boolean)
      .map((l) => JSON.parse(l) as Record<string, unknown>).filter((e) => String(e.event).startsWith("controller_"))
      .map(({ event_id: _, ts: _ts, run_id: _r, session_id: _s, pairing_id: _p, approver: _a, ...rest }) => rest);
    out.push({ what: "the event log", status: 0, body: events });
    const stored = JSON.parse(readFileSync(join(L.data, "controller-lanes.json"), "utf8")) as unknown;
    out.push({ what: "the lane records at the end", status: 0, body: stored });
    await L.stop(door);
    await endLeftovers(L.root);
  });
  return same(out, L.root);
}

/** A question of a remote lane through TypeScript, this program and TypeScript again: while it waits the owner does not
 *  change, either way, and after an end of the whole app in the middle of one, the other program has the lane and the
 *  question. */
async function change(): Promise<void> {
  const L = await engine();
  // Both programs run agents under the holder, as an installed LUCID does, so an agent lives through the change.
  const holder = process.env.LUCID_TEST_HOLDER || join(REPO, "native", "lucid-holder", "target", "release", "lucid-holder");
  const held = { LUCID_HOLDER_BIN: holder };
  await L.run(async () => {
    check("the holder is built (cargo build --release in native/lucid-holder)", existsSync(holder), holder);
    let by: Owner = "typescript";
    let door = await L.start(groups(by), {}, held);
    const { ask, look, parked, atRest } = caller(L, [], () => by);
    /** Who answers now; null while the group is between the two. */
    const owner = async (): Promise<Owner | null> => {
      const r = await L.ask("POST", "/api/controller/unpair", { name: "nobody" });
      return r.status !== 404 ? null : r.headers.has("date") ? "typescript" : "rust";
    };
    const token: string = (await ask("pair", "POST", "pair", null, { name: "p", workspace: L.ws, approverRoot: root.spki, spokeNode: spoke.id })).data.data!.token!;
    const lane: string = (await ask("spawn", "POST", "spawn", token, {})).data.data!.lane!.id;
    const there = async (when: string): Promise<void> => {
      const answer = await ask(`lanes ${when}`, "GET", "lanes", token);
      const listed = answer.data.data?.lanes;
      check(`the lanes are listed ${when}`, listed, answer);
      check(`the lane is there ${when}`, listed!.length === 1 && listed![0]?.id === lane && !listed![0].interrupted, listed);
    };
    const allow = async (when: string, waiting: Ask): Promise<void> => {
      const allowed = await ask(`allowed ${when}`, "POST", "decide", token, decisionFor(lane, waiting, true));
      check(`the decision lands ${when}`, allowed.status === 200, allowed);
    };
    const stored = (): { inFlight?: unknown; transcript: unknown[] } => {
      const file = JSON.parse(readFileSync(join(L.data, "controller-lanes.json"), "utf8")) as { lanes: { id: string; inFlight?: unknown; transcript: unknown[] }[] };
      return file.lanes.find((l) => l.id === lane)!;
    };
    /** How long the record's transcript was when the turn that waits now was sent. */
    let sent = 0;
    const asks = async (what: string): Promise<void> => {
      sent = stored().transcript.length;
      await ask(what, "POST", "prompt", token, { laneId: lane, text: "server" });
    };
    const marked = (when: string): void => {
      const record = stored();
      check(`the record keeps the turn ${when}`, record.inFlight && record.transcript.length === sent, record);
    };
    const ended = async (when: string): Promise<void> => {
      await atRest(lane, token);
      await until(`the record of the turn ${when}`, async () => !stored().inFlight && stored().transcript.length > sent);
      const turns = (await ask(`its result ${when}`, "GET", `result?laneId=${lane}`, token)).data.data!.turns!;
      check(`the turn ran to its end ${when}`, turns.at(-1)?.text.includes("Noted."), turns);
    };

    for (const to of ["rust", "typescript"] as const) {
      await asks(`a turn that asks before ${to}`);
      const waiting = await parked(lane, token);
      await L.give(door, groups(to));
      await Bun.sleep(3000);
      check(`no change to ${to} while a question waits`, (await owner()) === by, by);
      marked(`while a change to ${to} waits`);
      await allow(`before the change to ${to}`, waiting);
      await until(`the group at ${to}`, async () => (await owner()) === to);
      by = to;
      if (to === "rust") {
        // A stranger's upload is not kept: the token is looked at only once the body is read.
        const big = await L.ask("POST", "/api/controller/prompt", { text: "a".repeat(300_000) }, { "x-lucid-token": "nope" });
        check("a body over the limit is refused unread", big.status === 413, big.status);
      }
      await there(`at ${to}`);
      await ended(`at ${to}`);
    }

    for (const to of ["rust", "typescript"] as const) {
      await asks(`a turn that asks over a restart to ${to}`);
      await parked(lane, token);
      await L.stop(door);
      marked(`after an end in the middle of it, before ${to}`);
      door = await L.start(groups(to), {}, held);
      by = to;
      await there(`after a restart into ${to}`);
      const waiting = await until(`the question after a restart into ${to}`, async () => (await look(`ask?laneId=${lane}`, token)).data?.ask);
      await allow(`after a restart into ${to}`, waiting);
      await ended(`after a restart into ${to}`);
    }
    await L.stop(door);
    await endLeftovers(L.root);
  });
}

/** Ends what a holder still runs of this test: it outlives the programs on purpose. */
async function endLeftovers(base: string): Promise<void> {
  if (WINDOWS) return;
  for (const line of (await Bun.$`ps -eo pid=,args=`.text()).split("\n")) {
    if (line.includes(base)) try { process.kill(Number.parseInt(line, 10), "SIGKILL"); } catch { /* gone by now */ }
  }
}

/** What differs between two runs by chance gets one name. */
function same(seen: Seen[], base: string): Seen[] {
  const names = new Map<string, string>();
  const named = (kind: string, found: string): string => {
    const known = names.get(found) ?? `${kind}${names.size}`;
    names.set(found, known);
    return known;
  };
  const text = JSON.stringify(seen, (key, value: unknown) => {
    if (typeof value === "number" && (/(Ms|At|At_)$|^(at|ts|openedAt|expiresAt)$/.test(key) || value > 1e11)) return 0;
    if (["token", "runId", "hash", "createdAt", "digest", "sessionId"].includes(key) && typeof value === "string") return key.toUpperCase();
    return value;
  })
    .replaceAll(base, "ROOT")
    .replace(/lane-[0-9a-f]{8}/g, (m) => named("LANE", m))
    .replace(/\b[0-9a-f]{40}\b/g, (m) => named("COMMIT", m))
    .replace(/\b[0-9a-f]{32}\b/g, (m) => named("ASK", m))
    .replace(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g, (m) => named("UUID", m))
    .replace(/\b[0-9a-f]{16}\b/g, "ID16");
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
await change();
process.exit(differ ? 1 : 0);
