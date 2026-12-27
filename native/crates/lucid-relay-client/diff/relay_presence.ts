// Differential cases for relay_presence: imports the original TS and records inputs plus outputs.
//
// Scripted hook sequences run against FirestoreRelayPresence with an injected clock and a recording fetch.
// Every hook in a script is followed by `await flush()` (the Rust port drains inside flush(), the TS on a
// microtask; flushing after each hook makes both observable orders identical). Each case records the exact
// request sequence (url, method, lowercase headers, parsed JSON body, timeout) and every onLog call.
import { FirestoreRelayPresence, hashRelayRoomId, relayPresenceFromEnv } from "../../../../desktop/collab/relay_presence.ts";
import type { FirestoreRelayPresenceConfig, RelayPresenceEnvResult, RelayPresencePrincipal } from "../../../../desktop/collab/relay_presence.ts";

/** NaN/Infinity are not JSON: config numbers may be `{ "$num": "NaN" | "Infinity" | "-Infinity" }`. */
type Num = number | { $num: string };
const num = (v: Num | undefined) => (v === undefined || typeof v === "number" ? v : Number(v.$num));

interface ScriptConfig {
  projectId: string;
  databaseId?: string;
  retentionDays?: Num;
  maxPendingRooms?: number;
  activityThrottleMs?: Num;
  requestTimeoutMs?: Num;
  metadataTokenUrl?: string;
  firestoreUrl?: string;
}
interface Reply { status?: number; body?: string; throw?: string }
type Op =
  | { op: "advance"; ms: number }
  | { op: "hostStarted" | "hostReclaimed"; room: string; principal: RelayPresencePrincipal }
  | { op: "hostGrace" | "hostClosed"; room: string }
  | { op: "guestJoined"; room: string; peer: number; principal: RelayPresencePrincipal }
  | { op: "guestLeft"; room: string; peer: number }
  | { op: "activity"; room: string; role: "host" | "guest"; peer: number; kind: "heartbeat" | "binary" };
interface ScriptInput {
  config: ScriptConfig;
  start: number;
  responses: { metadata?: Reply[]; firestore?: Reply[] };
  script: Op[];
}

const DEFAULT_METADATA: Reply = { status: 200, body: JSON.stringify({ access_token: "tok-default", expires_in: 3600 }) };
const DEFAULT_FIRESTORE: Reply = { status: 200, body: "{}" };

const host: RelayPresencePrincipal = {
  uid: "host-uid", email: "host@example.test", admin: true, premium: false, effectivePremium: true,
  userAgent: "HostAgent raw-secret-user-agent",
};
const guest: RelayPresencePrincipal = {
  uid: "guest-uid", email: "guest@example.test", admin: false, premium: true, effectivePremium: true,
  userAgent: "GuestAgent raw-secret-user-agent",
};
const guest2: RelayPresencePrincipal = {
  uid: "ゲスト-2", email: "Ünï@例え.jp", admin: false, premium: false, effectivePremium: false, userAgent: "",
};
const host2: RelayPresencePrincipal = {
  uid: "host-2", email: "other-host@example.test", admin: false, premium: true, effectivePremium: true, userAgent: "UA2",
};

function maskTimestamps(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(maskTimestamps);
  if (v && typeof v === "object") {
    const out: Record<string, unknown> = {};
    for (const [k, e] of Object.entries(v)) out[k] = k === "timestampValue" ? "<ts>" : maskTimestamps(e);
    return out;
  }
  return v;
}

/** A recording fetch: replies per channel (GET = metadata token, PATCH = Firestore), defaults when exhausted. */
function recorder(responses: ScriptInput["responses"], timeoutMs: number, mask: boolean) {
  const requests: unknown[] = [];
  let metadataIdx = 0;
  let firestoreIdx = 0;
  const fetchImpl = (async (input: unknown, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const headers = Object.entries((init?.headers ?? {}) as Record<string, string>)
      .map(([k, v]) => [k.toLowerCase(), v])
      .sort((a, b) => (a[0]! < b[0]! ? -1 : a[0]! > b[0]! ? 1 : 0));
    const body = init?.body === undefined ? null : JSON.parse(String(init.body));
    const rec: Record<string, unknown> = { url: String(input), method, headers, body: mask ? maskTimestamps(body) : body, timeoutMs };
    if (mask && body) {
      const f = (body as { fields: Record<string, { timestampValue?: string }> }).fields;
      rec.expireDeltaMs = Date.parse(f.expireAt!.timestampValue!) - Date.parse(f.lastSeenAt!.timestampValue!);
    }
    requests.push(rec);
    const r = method === "PATCH"
      ? responses.firestore?.[firestoreIdx++] ?? DEFAULT_FIRESTORE
      : responses.metadata?.[metadataIdx++] ?? DEFAULT_METADATA;
    if (r.throw !== undefined) throw new Error(r.throw);
    return new Response(r.body ?? "", { status: r.status ?? 200 });
  }) as unknown as typeof fetch;
  return { requests, fetchImpl };
}

async function applyOp(p: FirestoreRelayPresence, op: Op, advance: (ms: number) => void): Promise<void> {
  switch (op.op) {
    case "advance": advance(op.ms); return;
    case "hostStarted": p.hostStarted(op.room, op.principal); break;
    case "hostReclaimed": p.hostReclaimed(op.room, op.principal); break;
    case "hostGrace": p.hostGrace(op.room); break;
    case "hostClosed": p.hostClosed(op.room); break;
    case "guestJoined": p.guestJoined(op.room, op.peer, op.principal); break;
    case "guestLeft": p.guestLeft(op.room, op.peer); break;
    case "activity": p.activity(op.room, op.role, op.peer, op.kind); break;
  }
  await p.flush();
}

async function runScript(input: ScriptInput) {
  let now = input.start;
  const c = input.config;
  const timeoutMs = num(c.requestTimeoutMs) ?? 5000;
  const { requests, fetchImpl } = recorder(input.responses, timeoutMs, false);
  const logs: unknown[] = [];
  let p: FirestoreRelayPresence;
  try {
    const config: FirestoreRelayPresenceConfig = {
      projectId: c.projectId,
      databaseId: c.databaseId,
      retentionDays: num(c.retentionDays),
      maxPendingRooms: c.maxPendingRooms,
      activityThrottleMs: num(c.activityThrottleMs),
      requestTimeoutMs: num(c.requestTimeoutMs),
      metadataTokenUrl: c.metadataTokenUrl,
      firestoreUrl: c.firestoreUrl,
      fetchImpl,
      now: () => now,
      onLog: (message, detail) => logs.push({ message, detail: detail ?? null }),
    };
    p = new FirestoreRelayPresence(config);
  } catch (e) {
    return { error: true, message: (e as Error).message };
  }
  for (const op of input.script) await applyOp(p, op, (ms) => { now += ms; });
  return { requests, logs };
}

// ---------- scripts ----------

const T0 = Date.parse("2026-07-17T12:00:00.000Z");
const R = "raw-room-id-must-never-leave-memory";
const adv = (ms: number): Op => ({ op: "advance", ms });
const started = (room = R, principal = host): Op => ({ op: "hostStarted", room, principal });
const joined = (peer: number, room = R, principal = guest): Op => ({ op: "guestJoined", room, peer, principal });
const left = (peer: number, room = R): Op => ({ op: "guestLeft", room, peer });
const act = (role: "host" | "guest", peer: number, kind: "heartbeat" | "binary", room = R): Op => ({ op: "activity", room, role, peer, kind });
const grace = (room = R): Op => ({ op: "hostGrace", room });
const closed = (room = R): Op => ({ op: "hostClosed", room });
const reclaimed = (room = R, principal = host): Op => ({ op: "hostReclaimed", room, principal });
const base: ScriptConfig = { projectId: "test-project", databaseId: "presence-db", retentionDays: 30, activityThrottleMs: 30_000 };
const s = (script: Op[], extra: Partial<ScriptInput> = {}, config: Partial<ScriptConfig> = {}): ScriptInput => ({
  config: { ...base, ...config }, start: T0, responses: {}, script, ...extra,
});
const tokenReply = (body: unknown, status = 200): Reply => ({ status, body: typeof body === "string" ? body : JSON.stringify(body) });

function scriptInputs(): [string, ScriptInput][] {
  return [
    ["ts lifecycle", s([
      started(), adv(1000), joined(7), adv(1000), act("guest", 7, "heartbeat"), adv(1000), act("guest", 7, "heartbeat"),
      adv(1000), act("guest", 7, "binary"), adv(1000), grace(), adv(1000), reclaimed(), adv(1000), left(7), adv(1000), closed(),
    ], { responses: { metadata: [tokenReply({ access_token: "ephemeral-adc-token", expires_in: 3600 })] } })],
    ["defaults config", s([started(), adv(5), closed()], {}, { databaseId: undefined, retentionDays: undefined, activityThrottleMs: undefined })],
    ["token refresh at expires minus 60s", s([
      started(), adv(59_999), act("host", 0, "heartbeat"), adv(1), act("host", 0, "binary"), adv(60_000), act("host", 0, "heartbeat"),
    ], { responses: { metadata: [tokenReply({ access_token: "t1", expires_in: 120 }), tokenReply({ access_token: "t2", expires_in: 120 }), tokenReply({ access_token: "t3", expires_in: 120 })] } }, { activityThrottleMs: 0 })],
    ["token expires_in missing defaults 300", s([
      started(), adv(239_999), act("host", 1, "heartbeat"), adv(1), act("host", 1, "binary"),
    ], { responses: { metadata: [tokenReply({ access_token: "a" }), tokenReply({ access_token: "b" })] } })],
    ["token expires_in short floors to 1s", s([
      started(), adv(999), act("host", 1, "heartbeat"), adv(1), act("host", 1, "binary"),
    ], { responses: { metadata: [tokenReply({ access_token: "a", expires_in: 30 }), tokenReply({ access_token: "b", expires_in: 30 })] } })],
    ["token expires_in string defaults 300", s([
      started(), adv(240_000), act("host", 1, "heartbeat"),
    ], { responses: { metadata: [tokenReply({ access_token: "a", expires_in: "3600" }), tokenReply({ access_token: "b", expires_in: 61.5 })] } })],
    ["token fractional expires", s([
      started(), adv(1499), act("host", 1, "heartbeat"), adv(1), act("host", 1, "binary"),
    ], { responses: { metadata: [tokenReply({ access_token: "a", expires_in: 61.5 }), tokenReply({ access_token: "b", expires_in: 61.5 })] } })],
    ["metadata 500 then ok", s([started(), adv(10), joined(1)], { responses: { metadata: [tokenReply("nope", 500)] } })],
    ["metadata empty token", s([started(), adv(10), joined(1)], { responses: { metadata: [tokenReply({ access_token: "", expires_in: 3600 })] } })],
    ["metadata token not string", s([started()], { responses: { metadata: [tokenReply({ access_token: 42 }), tokenReply({ expires_in: 5 })] } })],
    ["metadata invalid json", s([started(), adv(1), closed()], { responses: { metadata: [tokenReply("<html>")] } })],
    ["metadata transport throws", s([started(), adv(1), grace()], { responses: { metadata: [{ throw: "ECONNREFUSED" }, { throw: "ECONNREFUSED" }] } })],
    ["firestore 500 keeps token", s([started(), adv(1), joined(2), adv(1), left(2)], { responses: { firestore: [{ status: 500, body: "err" }, { status: 403, body: "" }] } })],
    ["firestore transport throws", s([started(), adv(1), closed()], { responses: { firestore: [{ throw: "reset" }] } })],
    ["firestore 3xx counts as failure", s([started()], { responses: { firestore: [{ status: 304, body: "" }] } })],
    ["hooks on unknown room are no-ops", s([
      reclaimed("nope"), grace("nope"), closed("nope"), joined(1, "nope"), left(1, "nope"), act("host", 0, "heartbeat", "nope"),
    ])],
    ["closed room ignores later hooks", s([
      started(), joined(1), adv(10), closed(), adv(10), closed(), grace(), reclaimed(), joined(2), left(1), act("host", 0, "heartbeat"),
    ])],
    ["restart after close", s([started(), adv(10), closed(), adv(10), started(R, host2), adv(5), act("host", 0, "heartbeat")])],
    ["hostStarted twice resets counts", s([started(), joined(1), act("host", 0, "heartbeat"), adv(100), started(R, host2)])],
    ["guest rejoin keeps insertion order", s([
      started(), adv(1), joined(9), adv(1), joined(3, R, guest2), adv(1), joined(9, R, guest2), adv(1), left(3), adv(1), left(3), adv(1), joined(3),
    ])],
    ["guest left twice and unknown", s([started(), joined(4), adv(2), left(4), adv(2), left(4), left(5), adv(2), act("guest", 4, "heartbeat")])],
    ["peak counts", s([started(), joined(1), joined(2), joined(3), left(1), left(2), joined(4), joined(1), adv(1), closed()])],
    ["activity throttling per key", s([
      started(), act("host", 0, "heartbeat"), adv(29_999), act("host", 0, "heartbeat"), act("host", 0, "binary"),
      act("guest", 0, "heartbeat"), act("host", 1, "heartbeat"), adv(1), act("host", 0, "heartbeat"), adv(1), act("host", 0, "binary"),
    ])],
    ["activity unknown guest peer still counts", s([started(), joined(1), adv(5), act("guest", 99, "heartbeat"), adv(5), act("guest", 1, "binary")])],
    ["activity for departed guest", s([started(), joined(1), adv(5), left(1), adv(5), act("guest", 1, "heartbeat")])],
    ["throttle state cleared on close", s([
      started(), act("host", 0, "heartbeat"), adv(10), closed(), adv(10), started(), act("host", 0, "heartbeat"),
    ])],
    ["throttle zero", s([started(), act("host", 0, "heartbeat"), act("host", 0, "heartbeat"), act("host", 0, "heartbeat")], {}, { activityThrottleMs: 0 })],
    ["grace and reclaim by other host", s([started(), joined(1), adv(100), grace(), adv(100), grace(), adv(100), reclaimed(R, host2)])],
    ["two rooms interleaved", s([
      started("room-a"), started("room-b", host2), joined(1, "room-a"), joined(1, "room-b", guest2), adv(50),
      closed("room-a"), act("guest", 1, "heartbeat", "room-b"), adv(50), closed("room-b"),
    ])],
    ["unicode and odd room ids", s([
      started("ルーム/🎉?#&="), started("a\u0000b"), act("host", 0, "heartbeat", "a\u0000b"), started(""), closed(""),
    ])],
    ["custom urls and ids", s([started(), adv(1), closed()], {}, {
      projectId: "  my project/é  ", databaseId: " db/x?y ", firestoreUrl: "  http://localhost:8080///  ",
      metadataTokenUrl: "  http://127.0.0.1:9999/token  ",
    })],
    ["blank optional strings fall back", s([started()], {}, { databaseId: "   ", firestoreUrl: "  ", metadataTokenUrl: "" })],
    ["request timeout passed", s([started()], {}, { requestTimeoutMs: 100 })],
    ["retention half day", s([started(), adv(1000), closed()], {}, { retentionDays: 0.5 })],
    ["retention fractional", s([started()], {}, { retentionDays: 1.5 })],
    ["retention expanded year", s([started(), adv(1), closed()], {}, { retentionDays: 3_000_000 })],
    ["retention beyond date range", s([started(), adv(1), joined(1), closed()], {}, { retentionDays: 100_000_000 })],
    ["leap day start", { ...s([started(), adv(1), act("host", 0, "binary"), adv(86_400_000), closed()]), start: Date.parse("2028-02-29T23:59:59.999Z") }],
    ["epoch start", { ...s([started(), adv(1), closed()]), start: 0 }],
    ["pre-epoch start", { ...s([started(), adv(500), closed()]), start: -31_536_000_123 }],
    ["max pending rooms 1 with flushes", s([started("a"), started("b"), started("c"), closed("a")], {}, { maxPendingRooms: 1 })],
    ["ctor blank project", s([], {}, { projectId: "   " })],
    ["ctor retention zero", s([], {}, { retentionDays: 0 })],
    ["ctor retention negative", s([], {}, { retentionDays: -1 })],
    ["ctor retention NaN", s([], {}, { retentionDays: { $num: "NaN" } })],
    ["ctor retention Infinity", s([], {}, { retentionDays: { $num: "Infinity" } })],
    ["ctor max pending zero", s([], {}, { maxPendingRooms: 0 })],
    ["ctor throttle negative", s([], {}, { activityThrottleMs: -1 })],
    ["ctor throttle NaN", s([], {}, { activityThrottleMs: { $num: "NaN" } })],
    ["ctor timeout zero", s([], {}, { requestTimeoutMs: 0 })],
    ["ctor timeout Infinity", s([], {}, { requestTimeoutMs: { $num: "Infinity" } })],
    ["ctor order project checked first", s([], {}, { projectId: "", retentionDays: -1, requestTimeoutMs: 0 })],
    ["ctor order retention before timeout", s([], {}, { retentionDays: 0, maxPendingRooms: 0, activityThrottleMs: -1, requestTimeoutMs: 0 })],
  ];
}

// ---------- relayPresenceFromEnv ----------

interface EnvInput { env: Record<string, string>; run: boolean }

async function runEnv(input: EnvInput) {
  const { requests, fetchImpl } = recorder({}, 5000, true);
  const logs: unknown[] = [];
  const saved = globalThis.fetch;
  globalThis.fetch = fetchImpl;
  try {
    let r: RelayPresenceEnvResult;
    try {
      r = relayPresenceFromEnv(input.env, (message, detail) => logs.push({ message, detail: detail ?? null }));
    } catch (e) {
      return { error: true, message: (e as Error).message };
    }
    const out: Record<string, unknown> = { presence: r.presence !== null, summary: r.summary };
    if (r.presence && input.run) {
      r.presence.hostStarted("env-room", host);
      await r.presence.flush?.();
      out.requests = requests;
      out.logs = logs;
    }
    return out;
  } finally {
    globalThis.fetch = saved;
  }
}

function envInputs(): [string, EnvInput][] {
  const fs = { RELAY_TELEMETRY: "firestore", RELAY_FIRESTORE_PROJECT: "env-proj" };
  return [
    ["empty", { env: {}, run: false }],
    ["off", { env: { RELAY_TELEMETRY: "off" }, run: false }],
    ["OFF padded", { env: { RELAY_TELEMETRY: "  OFF  " }, run: false }],
    ["blank", { env: { RELAY_TELEMETRY: "   " }, run: false }],
    ["off ignores bad retention", { env: { RELAY_TELEMETRY: "off", RELAY_FIRESTORE_RETENTION_DAYS: "abc" }, run: false }],
    ["unsupported mode", { env: { RELAY_TELEMETRY: "bigquery" }, run: false }],
    ["unsupported unicode mode", { env: { RELAY_TELEMETRY: "FİRESTORE" }, run: false }],
    ["firestore no project", { env: { RELAY_TELEMETRY: "firestore" }, run: false }],
    ["firestore blank project", { env: { RELAY_TELEMETRY: "Firestore", RELAY_FIRESTORE_PROJECT: "  " }, run: false }],
    ["empty firestore project beats firebase project", { env: { RELAY_TELEMETRY: "firestore", RELAY_FIRESTORE_PROJECT: "", RELAY_FIREBASE_PROJECT: "fb" }, run: false }],
    ["firebase project fallback", { env: { RELAY_TELEMETRY: " FIRESTORE ", RELAY_FIREBASE_PROJECT: "fb-proj" }, run: true }],
    ["firestore project preferred", { env: { ...fs, RELAY_FIREBASE_PROJECT: "fb-proj" }, run: true }],
    ["retention default", { env: fs, run: true }],
    ["retention empty string default", { env: { ...fs, RELAY_FIRESTORE_RETENTION_DAYS: "" }, run: true }],
    ["retention 7 padded", { env: { ...fs, RELAY_FIRESTORE_RETENTION_DAYS: " 7 " }, run: true }],
    ["retention hex", { env: { ...fs, RELAY_FIRESTORE_RETENTION_DAYS: "0x10" }, run: true }],
    ["retention exponent", { env: { ...fs, RELAY_FIRESTORE_RETENTION_DAYS: "1e1" }, run: true }],
    ["retention fractional", { env: { ...fs, RELAY_FIRESTORE_RETENTION_DAYS: "0.25" }, run: true }],
    ["retention garbage", { env: { ...fs, RELAY_FIRESTORE_RETENTION_DAYS: "abc" }, run: false }],
    ["retention zero", { env: { ...fs, RELAY_FIRESTORE_RETENTION_DAYS: "0" }, run: false }],
    ["retention negative", { env: { ...fs, RELAY_FIRESTORE_RETENTION_DAYS: "-1" }, run: false }],
    ["retention infinity", { env: { ...fs, RELAY_FIRESTORE_RETENTION_DAYS: "Infinity" }, run: false }],
    ["retention whitespace only", { env: { ...fs, RELAY_FIRESTORE_RETENTION_DAYS: "  " }, run: false }],
    ["database and urls", { env: { ...fs, RELAY_FIRESTORE_DATABASE: " analytics ", RELAY_FIRESTORE_URL: "http://emu:8080//", RELAY_METADATA_TOKEN_URL: " http://meta.local/tok " }, run: true }],
    ["blank database", { env: { ...fs, RELAY_FIRESTORE_DATABASE: "" }, run: true }],
  ];
}

const hashInputs = [
  "", "a", "abc", "raw-room-id-must-never-leave-memory", "ü", "ルーム🎉", "a\u0000b", "a/b?c#d e", "\n\t", "x".repeat(10_000),
  "AbCdEfGhIjKlMnOpQrStUv", "\u{10ffff}",
];

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  for (const input of hashInputs) out.push({ fn: "hashRelayRoomId", input, output: await hashRelayRoomId(input) });
  for (const [name, input] of envInputs()) out.push({ fn: "relayPresenceFromEnv", name, input, output: await runEnv(input) });
  for (const [name, input] of scriptInputs()) out.push({ fn: "presenceScript", name, input, output: await runScript(input) });
  return out;
}
