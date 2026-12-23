// Differential cases for store: imports the original TS and records inputs plus outputs.
//
// PairingStore mints random ids, tokens, argon2id hashes and timestamps, so `pair` cases record validation
// outcomes and the pairing/file shape with those four values masked. Loading, lane bookkeeping, CRL advance
// and verify run against fixed store files (deterministic) and record exact results plus the rewritten file.
// The argon2 interop fixture (tests/fixtures/store_argon2.json) is minted once by the TS store and then reused,
// so regenerating differential.json stays commit-stable.
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PAIRING_NAME_RE, PairingStore, SPOKE_NODE_RE, isLaneCount } from "../../../../desktop/controller/store.ts";
import type { Pairing, RemotePolicy } from "../../../../desktop/controller/store.ts";

const FIXTURE = new URL("../tests/fixtures/store_argon2.json", import.meta.url).pathname;

interface Argon2Fixture {
  token: string;
  wrongToken: string;
  file: string;
}

// Read without a separate existence check (no check-then-use race); a missing file reads as null.
function readIfExists(path: string): string | null {
  try {
    return readFileSync(path, "utf8");
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw e;
  }
}

async function argon2Fixture(): Promise<Argon2Fixture> {
  const existing = readIfExists(FIXTURE);
  if (existing !== null) return JSON.parse(existing) as Argon2Fixture;
  const dir = mkdtempSync(join(tmpdir(), "store-fixture-"));
  try {
    const file = join(dir, "pairings.json");
    const store = new PairingStore(file);
    const remote: RemotePolicy = { root: "R".repeat(64), approvalHours: 4, offTask: true, crl: { version: 1, serials: ["s1"] } };
    const a = await store.pair("hermes", "/work/space", remote, 3, `n_${"a".repeat(32)}`);
    const b = await store.pair("observer", "/work/other", undefined, undefined, undefined, true);
    if (!a.ok || !b.ok) throw new Error("fixture pair failed");
    store.addLane(a.pairing.id, "lane-1");
    // a well-formed token for the same id with a different secret
    const wrongToken = `${a.token.slice(0, 26)}${a.token.at(26) === "A" ? "B" : "A"}${a.token.slice(27)}`;
    const fx: Argon2Fixture = { token: a.token, wrongToken, file: readFileSync(file, "utf8") };
    // "wx": create only, never overwrite a fixture that appeared meanwhile.
    writeFileSync(FIXTURE, JSON.stringify(fx, null, 2) + "\n", { flag: "wx" });
    return fx;
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const ROOT = "A".repeat(43);
const SPOKE = `n_${"0123456789abcdef".repeat(2)}`;
const remote = (over: Record<string, unknown> = {}, crl: Record<string, unknown> = {}) => ({
  root: ROOT,
  approvalHours: 2,
  offTask: false,
  ...over,
  crl: { version: 0, serials: [], ...crl },
});

function base(over: Record<string, unknown> = {}): Record<string, unknown> {
  return { id: "0011223344556677", name: "hermes", workspace: "/w", hash: "$argon2id$v=19$m=65536,t=2,p=1$x$y", createdAt: "2026-01-01T00:00:00.000Z", lanes: [], ...over };
}
const file = (pairings: unknown): string => JSON.stringify({ pairings }, null, 2) + "\n";

function withDir<T>(fn: (dir: string) => T): T {
  const dir = mkdtempSync(join(tmpdir(), "store-diff-"));
  try {
    return fn(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
async function withDirAsync<T>(fn: (dir: string) => Promise<T>): Promise<T> {
  const dir = mkdtempSync(join(tmpdir(), "store-diff-"));
  try {
    return await fn(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function readJson(path: string): unknown {
  const text = readIfExists(path);
  return text === null ? null : JSON.parse(text);
}

const mask = (p: Pairing) => ({ ...p, id: "<id>", hash: "<hash>", createdAt: "<createdAt>" });

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  const fx = await argon2Fixture();

  // --- pure predicates ---
  for (const s of ["", SPOKE, `n_${"A".repeat(32)}`, `n_${"a".repeat(31)}`, `n_${"a".repeat(33)}`, `N_${"a".repeat(32)}`, `n_${"g".repeat(32)}`, ` ${SPOKE}`, `${SPOKE}\n`, `n_${"é".repeat(32)}`]) {
    out.push({ fn: "isSpokeNode", input: s, output: SPOKE_NODE_RE.test(s) });
  }
  for (const s of ["", "a", "hermes", "Hermes 2.0_x-y", " lead", "-x", ".x", "_x", "a".repeat(48), "a".repeat(49), "héllo", "a/b", "a\\b", "a\nb", "a\tb", "9", "ключ"]) {
    out.push({ fn: "isPairingName", input: s, output: PAIRING_NAME_RE.test(s) });
  }
  for (const n of [-1, 0, 1, 2, 7, 8, 9, 100]) out.push({ fn: "isLaneCount", input: n, output: isLaneCount(n) });

  // --- pair: validation and shape on a fresh (or pre-filled) store ---
  type PairIn = { name: string; workspace: string; remote?: unknown; maxLanes?: number; spokeNode?: string; readOnly?: boolean; existing?: string; verify?: boolean };
  const pairs: PairIn[] = [
    { name: "hermes", workspace: "/work/space", verify: true },
    { name: "observer", workspace: "/w", readOnly: true },
    { name: "full", workspace: "C:\\work\\ключ", remote: remote({ presence: "required" }, { version: 5, serials: ["a", "b"], nextUpdate: 1700000000 }), maxLanes: 8, spokeNode: SPOKE, verify: true },
    { name: "rw", workspace: "/w", readOnly: false },
    { name: "", workspace: "/w" },
    { name: " bad", workspace: "/w" },
    { name: "a".repeat(49), workspace: "/w" },
    { name: "hermes", workspace: "/w", existing: file([base()]) },
    { name: "other", workspace: "/w", existing: file([base()]) },
    { name: "hermes", workspace: "/w", existing: "not json" },
    { name: "r", workspace: "/w", remote: remote({ root: "short" }) },
    { name: "r", workspace: "/w", remote: remote({ root: "A".repeat(40) }) },
    { name: "r", workspace: "/w", remote: remote({ root: "A".repeat(400) }) },
    { name: "r", workspace: "/w", remote: remote({ root: "A".repeat(401) }) },
    { name: "r", workspace: "/w", remote: remote({ root: `${"A".repeat(42)}=` }) },
    { name: "r", workspace: "/w", remote: remote({ approvalHours: 0 }) },
    { name: "r", workspace: "/w", remote: remote({ approvalHours: 1 }) },
    { name: "r", workspace: "/w", remote: remote({ approvalHours: 24 }) },
    { name: "r", workspace: "/w", remote: remote({ approvalHours: 25 }) },
    { name: "r", workspace: "/w", remote: remote({}, { version: 2 ** 53 - 1 }) },
    { name: "r", workspace: "/w", remote: remote({}, { version: 2 ** 53 }) },
    { name: "r", workspace: "/w", remote: remote({}, { nextUpdate: 0 }) },
    { name: "r", workspace: "/w", remote: remote({}, { nextUpdate: 2 ** 53 }) },
    { name: "m", workspace: "/w", maxLanes: 0 },
    { name: "m", workspace: "/w", maxLanes: 1 },
    { name: "m", workspace: "/w", maxLanes: 9 },
    { name: "m", workspace: "/w", maxLanes: -3 },
    { name: "s", workspace: "/w", spokeNode: "" },
    { name: "s", workspace: "/w", spokeNode: SPOKE.toUpperCase() },
    { name: "order", workspace: "/w", remote: remote({ root: "x" }), maxLanes: 0, spokeNode: "bad" },
    { name: "order2", workspace: "/w", maxLanes: 0, spokeNode: "bad" },
  ];
  for (const p of pairs) {
    const output = await withDirAsync(async (dir) => {
      const path = join(dir, "sub", "pairings.json");
      if (p.existing !== undefined) {
        mkdirSync(join(dir, "sub"));
        writeFileSync(path, p.existing);
      }
      const store = new PairingStore(path);
      const r = await store.pair(p.name, p.workspace, p.remote as RemotePolicy | undefined, p.maxLanes, p.spokeNode, p.readOnly ?? false);
      if (!r.ok) return { ok: false, error: r.error, file: p.existing === undefined ? readJson(path) : readFileSync(path, "utf8") };
      const saved = readJson(path) as { pairings: Pairing[] };
      return {
        ok: true,
        pairing: mask(r.pairing),
        file: { pairings: saved.pairings.map((x) => (x.id === r.pairing.id ? mask(x) : x)) },
        tokenOk: new RegExp(`^lucidctl_${r.pairing.id}_[A-Za-z0-9_-]{43}$`).test(r.token),
        idOk: /^[0-9a-f]{16}$/.test(r.pairing.id),
        hashOk: r.pairing.hash.startsWith("$argon2id$"),
        createdAtOk: /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/.test(r.pairing.createdAt),
        verified: p.verify ? (await store.verify(r.token))?.name ?? null : null,
      };
    });
    out.push({ fn: "pair", input: { ...p, remote: p.remote ?? null, existing: p.existing ?? null, verify: p.verify ?? false }, output });
  }

  // --- load: broken detection and what the store holds (TS-written fixture file included) ---
  const loads: (string | null | { dir: true })[] = [
    null,
    { dir: true },
    fx.file,
    "",
    "not json",
    "null",
    "[]",
    "{}",
    '{"pairings":{}}',
    file([]),
    file([base()]),
    file([base({ readOnly: true, maxLanes: 8, spokeNode: SPOKE, remote: remote({ presence: "required" }, { version: 3, serials: ["x"], nextUpdate: 9 }) })]),
    file([base({ id: 7 })]),
    file([base({ lanes: [1] })]),
    file([base({ lanes: "a" })]),
    file([base({ readOnly: "yes" })]),
    file([base({ readOnly: false })]),
    file([base({ maxLanes: 0 })]),
    file([base({ maxLanes: 2.5 })]),
    file([base({ maxLanes: 8.0 })]),
    file([base({ spokeNode: "n_x" })]),
    file([base({ spokeNode: null })]),
    file([base({ remote: null })]),
    file([base({ remote: remote({ presence: "optional" }) })]),
    file([base({ remote: remote({ approvalHours: 1.5 }) })]),
    file([base({ remote: remote({ approvalHours: "2" }) })]),
    file([base({ remote: remote({ offTask: 1 }) })]),
    file([base({ remote: remote({}, { version: -1 }) })]),
    file([base({ remote: remote({}, { version: 2 ** 53 }) })]),
    file([base({ remote: remote({}, { serials: [1] }) })]),
    file([base({ remote: remote({}, { nextUpdate: -5 }) })]),
    file([base({ remote: { root: ROOT, approvalHours: 2, offTask: false } })]),
    file([base(), base({ id: "8899aabbccddeeff", name: "two", lanes: ["l1", "l2"] })]),
    file([base(), null]),
    file([base({ extra: "kept by TS" })]),
  ];
  for (const content of loads) {
    const output = withDir((dir) => {
      const path = join(dir, "pairings.json");
      if (content && typeof content === "object") mkdirSync(path);
      else if (typeof content === "string") writeFileSync(path, content);
      const store = new PairingStore(path);
      const parsed = typeof content === "string" ? (() => { try { return JSON.parse(content) as { pairings?: unknown }; } catch { return null; } })() : null;
      const ids = Array.isArray(parsed?.pairings) ? (parsed.pairings as { id?: unknown }[]).filter((p) => p && typeof p.id === "string").map((p) => p.id as string) : [];
      return {
        // a filesystem message is runtime specific: only the prefix is compared for "unreadable"
        broken: store.broken,
        byId: Object.fromEntries(ids.map((id) => [id, store.byId(id)])),
      };
    });
    out.push({ fn: "load", input: content, output });
  }

  // --- ops: deterministic sequences on a fixed store file, recording each result and the file after ---
  const two = file([
    base({ lanes: ["l1"] }),
    base({ id: "8899aabbccddeeff", name: "two", lanes: ["l2", "l3"], remote: remote({}, { version: 2, serials: ["s"] }) }),
    base({ id: "fedcba9876543210", name: "held", remote: remote({}, { version: 4, serials: [], nextUpdate: 100 }) }),
  ]);
  type Op = [string, ...unknown[]];
  const seqs: { content: string; ops: Op[] }[] = [
    { content: two, ops: [["addLane", "0011223344556677", "l9"], ["pairingForLane", "l9"], ["byId", "0011223344556677"]] },
    { content: two, ops: [["addLane", "nope", "l9"]] },
    { content: two, ops: [["addLane", "0011223344556677", "l1"], ["removeLane", "0011223344556677", "l1"]] },
    { content: two, ops: [["removeLane", "0011223344556677", "missing"]] },
    { content: two, ops: [["removeLane", "8899aabbccddeeff", "l2"], ["pairingForLane", "l2"], ["pairingForLane", "l3"]] },
    { content: two, ops: [["retainLanes", ["l1", "l2", "l3"]]] },
    { content: two, ops: [["retainLanes", ["l3"]], ["byId", "8899aabbccddeeff"]] },
    { content: two, ops: [["retainLanes", []]] },
    { content: two, ops: [["unpair", "two"], ["byId", "8899aabbccddeeff"], ["unpair", "two"], ["pairingForLane", "l2"]] },
    { content: two, ops: [["unpair", "nobody"]] },
    { content: two, ops: [["advanceCrl", "8899aabbccddeeff", { version: 3, serials: ["s", "t"] }]] },
    { content: two, ops: [["advanceCrl", "8899aabbccddeeff", { version: 2, serials: ["new"] }]] },
    { content: two, ops: [["advanceCrl", "8899aabbccddeeff", { version: 1, serials: [] }]] },
    { content: two, ops: [["advanceCrl", "8899aabbccddeeff", { version: 9, serials: [], nextUpdate: 50 }], ["advanceCrl", "8899aabbccddeeff", { version: 10, serials: ["z"] }]] },
    { content: two, ops: [["advanceCrl", "fedcba9876543210", { version: 5, serials: ["x"] }]] },
    { content: two, ops: [["advanceCrl", "fedcba9876543210", { version: 5, serials: ["x"], nextUpdate: 200 }]] },
    { content: two, ops: [["advanceCrl", "0011223344556677", { version: 5, serials: [] }]] },
    { content: two, ops: [["advanceCrl", "missing", { version: 5, serials: [] }]] },
    { content: "garbage", ops: [["addLane", "x", "l"], ["removeLane", "x", "l"], ["retainLanes", []], ["unpair", "hermes"], ["byId", "x"], ["pairingForLane", "l"], ["advanceCrl", "x", { version: 1, serials: [] }]] },
    { content: two, ops: [["verify", null], ["verify", ""], ["verify", "lucidctl_0011223344556677_short"], ["verify", `lucidctl_ffffffffffffffff_${"A".repeat(43)}`], ["verify", `lucidctl_0011223344556677_${"A".repeat(43)}`]] },
    { content: fx.file, ops: [["verify", fx.token], ["verify", fx.wrongToken], ["verify", ` ${fx.token}`], ["verify", fx.token.toUpperCase()]] },
    { content: fx.file, ops: [["unpair", "hermes"], ["verify", fx.token]] },
    { content: "garbage", ops: [["verify", fx.token]] },
  ];
  for (const seq of seqs) {
    const output = await withDirAsync(async (dir) => {
      const path = join(dir, "pairings.json");
      writeFileSync(path, seq.content);
      const store = new PairingStore(path);
      const results: unknown[] = [];
      for (const [op, ...args] of seq.ops) {
        switch (op) {
          case "addLane": results.push(store.addLane(args[0] as string, args[1] as string) ?? null); break;
          case "removeLane": results.push(store.removeLane(args[0] as string, args[1] as string) ?? null); break;
          case "retainLanes": results.push(store.retainLanes(new Set(args[0] as string[])) ?? null); break;
          case "unpair": results.push(store.unpair(args[0] as string)); break;
          case "byId": results.push(store.byId(args[0] as string)); break;
          case "pairingForLane": results.push(store.pairingForLane(args[0] as string)); break;
          case "advanceCrl": results.push(store.advanceCrl(args[0] as string, args[1] as RemotePolicy["crl"]) ?? null); break;
          case "verify": results.push((await store.verify(args[0] as string | null))?.id ?? null); break;
          default: throw new Error(`unknown op ${op}`);
        }
      }
      const text = readFileSync(path, "utf8");
      return { results, rewritten: text !== seq.content, file: text === seq.content ? null : JSON.parse(text) };
    });
    out.push({ fn: "ops", input: seq, output });
  }
  return out;
}
