// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for the lanes (src/lanes): harness/omp/engine_channel.ts, harness/omp/engine_endpoint.ts,
// desktop/lane_channel.ts and the proof and the record of desktop/lane_holder.ts.
// - mac / proof / holder_proof: the signed request, the signed reply and the handshake proof, in hex.
// - round_trip: one request as a lane signs it, authenticated and answered by the engine's side.
// - authenticate: requests in order on one set of lanes; out = the lane each one is, or null.
// - admits, without_agent_token, routes, shapes: the pure rules.
// - record: a holder record as the engine writes it; Rust reads it and writes the same bytes.
// - endpoint: the endpoint file's text.
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CHANNEL_MAC_HEADER, CHANNEL_NONCE_HEADER, CHANNEL_PROOF_HEADER, CHANNEL_TIME_HEADER, channelProof, channelRequestMac, isChannelKey, isChannelNonce, isChannelTime } from "../../../../harness/omp/engine_channel.ts";
import { writeEngineEndpoint } from "../../../../harness/omp/engine_endpoint.ts";
import { CHANNEL_ROUTES, LaneChannels, answerChannel, channelAdmits, withoutAgentToken } from "../../../../desktop/lane_channel.ts";
import { holderProof, type HeldLaneRecord } from "../../../../desktop/lane_holder.ts";

const KEY_A = "0f".repeat(32);
const KEY_B = "a1b2c3d4".repeat(8);
const NONCE = "00112233445566778899aabbccddeeff";
const NOW = 1_800_000_000_000;

interface Signed { method: string; url: string; nonce: string; time: string; body: string; mac: string }
function sign(key: string, method: string, url: string, nonce: string, time: number, body: string): Signed {
  const u = new URL(`http://127.0.0.1:4000${url}`);
  return { method, url, nonce, time: String(time), body, mac: channelRequestMac(key, nonce, method, u.pathname + u.search, String(time), Buffer.from(body, "utf8")) };
}
function request(s: Signed, headers: Record<string, string | null> = {}): Request {
  const h = new Headers();
  const all: Record<string, string | null> = { [CHANNEL_NONCE_HEADER]: s.nonce, [CHANNEL_TIME_HEADER]: s.time, [CHANNEL_MAC_HEADER]: s.mac, ...headers };
  for (const [k, v] of Object.entries(all)) if (v !== null) h.set(k, v);
  return new Request(`http://127.0.0.1:4000${s.url}`, { method: s.method, headers: h, ...(s.method === "GET" ? {} : { body: s.body }) });
}

const RECORD: HeldLaneRecord = {
  v: 1, laneId: "lane-0123abcd", holderId: "lane-0123abcd-9f3a", endpoint: "/data/lane-holders/lane-0123abcd-9f3a.sock", token: "t".repeat(64),
  pid: 4242, childPid: 4243, start: "8812345", childStart: "8812399", channel: KEY_A, name: "docs \u2713", cwd: "/home/u/work tree", model: "p/chat",
  sessionId: "s-1", started: true, canLoadSession: true, turns: 3,
  transcript: [
    { role: "user", text: "fix \"it\"\n[attached 1 image]" },
    { role: "assistant", text: "[ran: bash]\ndone \u{1F600}", thinking: "hm", tools: [{ id: "c1", name: "execute", detail: "bash", input: "{\"command\":\"ls\"}", ok: true, elapsedMs: 12 }], error: "late" },
  ],
  supervised: false, autoApprove: true, remote: null, hubSessionId: "hub-1", createdAt: NOW - 5000, consumed: 9001, lastRequestId: 7,
  inFlight: { requestId: 7, offset: 8000, text: "go on", at: NOW - 100, answered: [1, "ask-2"] }, runtime: null, worktree: null,
};
const IDLE: HeldLaneRecord = {
  ...RECORD, laneId: "lane-ffffffff", holderId: "lane-ffffffff-0000", start: null, childStart: null, sessionId: null, started: false, canLoadSession: false, turns: 0, transcript: [],
  supervised: true, autoApprove: false, remote: { approvalMs: 7_200_000, offTask: true }, hubSessionId: null, inFlight: null, runtime: "1.2.3-abc",
  worktree: { path: "/w/t", branch: "lane/x", gitdir: "/repo/.git/worktrees/x" } as HeldLaneRecord["worktree"],
};

export async function cases(): Promise<Record<string, { in: unknown; out: unknown }[]>> {
  const macs = [
    [KEY_A, NONCE, "GET", "/api/checkout/write?target=lane-0123abcd&path=a%20b.md&waitMs=25000", String(NOW), ""],
    [KEY_A, NONCE, "POST", "/api/checkin", String(NOW), "{\"from\":\"lane-0123abcd\",\"to\":\"master\",\"text\":\"h\u00e9 \u{1F600}\"}"],
    [KEY_B, "ffffffffffffffffffffffffffffffff", "POST", "/api/git/exec", "1", "{}"],
    [KEY_B, NONCE, "GET", "/api/fleet/status", "999999999999999", ""],
  ] as const;
  const mac0 = channelRequestMac(KEY_A, NONCE, "GET", "/api/fleet/status", String(NOW), Buffer.alloc(0));

  const round: { in: unknown; out: unknown }[] = [];
  for (const [lane, key, method, url, body, status, reply] of [
    ["lane-0123abcd", KEY_A, "GET", "/api/checkout/write?target=lane-0123abcd&path=notes.md&waitMs=0", "", 200, "{\"ok\":true,\"data\":{\"block\":false}}"],
    ["lane-0123abcd", KEY_A, "POST", "/api/checkin", "{\"from\":\"lane-0123abcd\",\"to\":\"master\",\"text\":\"hi\"}", 200, "{\"ok\":true,\"data\":{\"ok\":false,\"reason\":\"unknown session \\\"x\\\" - call checkin_peers for the live ids\"}}"],
    ["lane-ffffffff", KEY_B, "GET", "/api/interject/pending?target=lane-ffffffff", "", 403, "{\"ok\":false,\"error\":\"forbidden\"}"],
    ["lane-ffffffff", KEY_B, "POST", "/api/agent/beat", "{\"session\":\"s-9\"}", 204, ""],
  ] as const) {
    const channels = new LaneChannels();
    channels.register("lane-0123abcd", KEY_A);
    channels.register("lane-ffffffff", KEY_B);
    const signed = sign(key, method, url, NONCE, NOW - 5, body);
    const req = request(signed);
    const ch = await channels.authenticate(req, new URL(req.url), NOW);
    const res = await answerChannel(ch!, new Response(status === 204 ? null : reply, { status }));
    round.push({ in: { lanes: [["lane-0123abcd", KEY_A], ["lane-ffffffff", KEY_B]], request: signed, now: NOW, status, reply }, out: { lane: ch!.laneId, proof: res.headers.get(CHANNEL_PROOF_HEADER), body: await res.text() } });
  }

  const good = sign(KEY_A, "GET", "/api/fleet/status", NONCE, NOW, "");
  const other = sign(KEY_B, "POST", "/api/checkin", "0123456789abcdef0123456789abcdef", NOW + 59_000, "{\"from\":\"lane-ffffffff\"}");
  const seq: { s: Signed; headers?: Record<string, string | null>; now: number }[] = [
    { s: good, now: NOW },
    { s: good, now: NOW + 1 },                                           // the same nonce again
    { s: other, now: NOW },
    { s: { ...other, nonce: "1123456789abcdef0123456789abcdef" }, now: NOW }, // another nonce than was signed
    { s: { ...other, nonce: "2123456789abcdef0123456789abcdef", body: "{\"from\":\"lane-0123abcd\"}" }, now: NOW },
    { s: sign(KEY_A, "GET", "/api/fleet/status", "3123456789abcdef0123456789abcdef", NOW - 60_001, ""), now: NOW },
    { s: sign(KEY_A, "GET", "/api/fleet/status", "4123456789abcdef0123456789abcdef", NOW - 60_000, ""), now: NOW },
    { s: sign(KEY_A, "GET", "/api/fleet/status", "5123456789abcdef0123456789abcdef", NOW, ""), headers: { [CHANNEL_MAC_HEADER]: null }, now: NOW },
    { s: sign(KEY_A, "GET", "/api/fleet/status", "6123456789ABCDEF0123456789abcdef", NOW, ""), now: NOW },
    { s: sign("ee".repeat(32), "GET", "/api/fleet/status", "7123456789abcdef0123456789abcdef", NOW, ""), now: NOW },
    { s: { ...sign(KEY_A, "GET", "/api/fleet/status?x=1", "8123456789abcdef0123456789abcdef", NOW, ""), url: "/api/fleet/status?x=2" }, now: NOW },
    { s: { ...sign(KEY_A, "GET", "/api/fleet/status", "9123456789abcdef0123456789abcdef", NOW, ""), method: "POST" }, now: NOW },
    { s: sign(KEY_A, "GET", "/api/x/../fleet/status?a=b%20c", "a123456789abcdef0123456789abcdef", NOW, ""), now: NOW },
  ];
  const channels = new LaneChannels();
  channels.register("lane-0123abcd", KEY_A);
  channels.register("lane-ffffffff", KEY_B);
  channels.register("lane-bad", "nope");
  const who: (string | null)[] = [];
  for (const { s, headers, now } of seq) {
    const req = request(s, headers);
    who.push((await channels.authenticate(req, new URL(req.url), now))?.laneId ?? null);
  }

  const admits = [
    ["lane-a", "/api/fleet/status", "", null],
    ["lane-a", "/api/fleet/status?target=lane-b", "", null],
    ["lane-a", "/api/sandbox/grant", "", null],
    ["lane-a", "/api/checkout/write?target=lane-a&path=x", "", null],
    ["lane-a", "/api/checkout/write?path=x", "", null],
    ["lane-a", "/api/checkout/write?target=lane-a&target=lane-b", "", null],
    ["lane-a", "/api/checkin", "{\"from\":\"lane-a\"}", null],
    ["lane-a", "/api/checkin", "{\"from\":\"lane-b\"}", null],
    ["lane-a", "/api/checkin", "{\"from\":7}", null],
    ["lane-a", "/api/checkin", "[\"from\"]", null],
    ["lane-a", "/api/checkin", "not json", null],
    ["lane-a", "/api/checkin?target=lane-a", "{\"from\":\"lane-a\",\"from \":1}", null],
    ["lane-a", "/api/agent/beat", "{\"session\":\"s-1\"}", "s-1"],
    ["lane-a", "/api/agent/beat", "{\"session\":\"s-1\"}", "s-2"],
    ["lane-a", "/api/agent/beat", "{\"session\":\"s-1\"}", null],
    ["lane-a", "/api/git/exec", "{\"target\":\"lane-a\",\"args\":[\"status\"]}", null],
    ["lane-a", "/api/checkout/gate?target=lane%2Da&command=git+add+-A", "", null],
    ["lane-a", "/api/fleet/status/", "", null],
  ] as const;

  const envs: Record<string, string>[] = [
    { LUCID_DEV_URL: "http://127.0.0.1:4317/?t=secret123&x=a b", LUCID_INTERJECT_URL: "http://127.0.0.1:4317/api/interject/pending?target=lane-a&t=secret123", HOME: "/home/u", OTHER: "has secret123 inside", PATH: "/bin" },
    { LUCID_A: "https://h/p?t=", LUCID_B: "HTTP://h/p?t=one&t=two&u=%41", LUCID_C: "ftp://h/?t=zzz", NOT_LUCID: "http://h/?t=zzz", LUCID_D: "http://[bad", KEEP: "zzz", DROP: "xoney" },
    { LUCID_X: "http://h/?q=1", A: "b" },
  ];

  const dir = mkdtempSync(join(tmpdir(), "lanes-diff-"));
  const endpoint = [[4317, 99], [65535, 1]].map(([port, pid]) => {
    const path = join(dir, "engine-endpoint.json");
    writeEngineEndpoint(path, port!, pid!);
    return { in: [port, pid], out: readFileSync(path, "utf8") };
  });
  rmSync(dir, { recursive: true, force: true });

  return {
    mac: macs.map((m) => ({ in: m, out: channelRequestMac(m[0], m[1], m[2], m[3], m[4], Buffer.from(m[5], "utf8")) })),
    proof: ([[KEY_A, mac0, 200, "{\"ok\":true}"], [KEY_A, mac0, 204, ""], [KEY_B, mac0, 500, "h\u00e9"]] as const).map((p) => ({ in: p, out: channelProof(p[0], p[1], p[2], Buffer.from(p[3], "utf8")) })),
    holder_proof: ([["a".repeat(64), "holder", NONCE], ["a".repeat(64), "engine", NONCE], ["t\u00f6ken", "engine", "ffeeddccbbaa99887766554433221100"]] as const).map((p) => ({ in: p, out: holderProof(p[0], p[1], p[2]) })),
    shapes: [KEY_A, KEY_A.toUpperCase(), KEY_A.slice(1), NONCE, "", "0", "123456789012345", "1234567890123456", "12a", " 1"].map((s) => ({ in: s, out: [isChannelKey(s), isChannelNonce(s), isChannelTime(s)] })),
    round_trip: round,
    authenticate: [{ in: { lanes: [["lane-0123abcd", KEY_A], ["lane-ffffffff", KEY_B], ["lane-bad", "nope"]], requests: seq.map(({ s, headers, now }) => ({ request: s, mac: headers && headers[CHANNEL_MAC_HEADER] === null ? null : s.mac, now })) }, out: who }],
    admits: admits.map(([lane, url, body, session]) => ({ in: { lane, url, body, session }, out: channelAdmits({ laneId: lane, key: KEY_A, mac: mac0, body: Buffer.from(body, "utf8") }, new URL(`http://127.0.0.1:4000${url}`), () => session) })),
    without_agent_token: envs.map((env) => ({ in: env, out: withoutAgentToken(env) })),
    routes: [{ in: null, out: Object.entries(CHANNEL_ROUTES).map(([route, s]) => [route, s ? [s.in, s.field, s.is] : null]) }],
    record: [RECORD, IDLE].map((r) => ({ in: JSON.stringify(r), out: JSON.stringify(r) })),
    endpoint,
  };
}
