// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/egress_proxy_requests.test.ts: P-POLICY.4 (ADR-0843), what the proxy accepts as a request and what
// it sends to the resolver. Loopback only, with an injected decision and a stand-in resolver.

import { afterEach, expect, test } from "bun:test";
import { createSocket, type Socket } from "node:dgram";
import { connect } from "node:net";
import { decideEgress, EgressProxy, parseDnsQuery } from "./egress_proxy.ts";

const label = (s: string) => Buffer.concat([Buffer.from([s.length]), Buffer.from(s, "latin1")]);
const question = (labels: string[], type = 1, cls = 1) => Buffer.concat([...labels.map(label), Buffer.from([0, type >> 8, type & 255, cls >> 8, cls & 255])]);
const header = (qd: number, ar = 0, flags = 0x0120) => Buffer.from([0xab, 0xcd, flags >> 8, flags & 255, 0, qd, 0, 0, 0, 0, 0, ar]);
/** An EDNS record: UDP size 1232, one option of four bytes. */
const OPT = Buffer.from([0, 0, 41, 0x04, 0xd0, 0, 0, 0, 0, 0, 8, 0, 10, 0, 4, 1, 2, 3, 4]);
const OPT_SIZE_ONLY = Buffer.from([0, 0, 41, 0x04, 0xd0, 0, 0, 0, 0, 0, 0]);
const ok = question(["example", "com"]);

let proxy: EgressProxy | null = null;
let resolver: Socket | null = null;
afterEach(async () => { await proxy?.stop(); proxy = null; resolver?.close(); resolver = null; });

/** Start the proxy over a stand-in resolver; `ask` returns the reply code and what the resolver received. */
async function start(): Promise<(packet: Uint8Array) => Promise<{ rcode: number; sent: Buffer[] }>> {
  const up = resolver = createSocket("udp4");
  let sent: Buffer[] = [];
  up.on("message", (m, r) => { sent.push(m); const a = Buffer.from(m); a[2] = 0x81; a[3] = 0x80; up.send(a, r.port, r.address); });
  await new Promise<void>((r) => up.bind(0, "127.0.0.1", () => r()));
  // Wide on purpose: a malformed name must be refused by the proxy itself, not by this decision.
  proxy = new EgressProxy({ decide: (h) => ({ verdict: h.endsWith(".com") ? "allow" : "prompt", via: "test" }), upstream: { host: "127.0.0.1", port: up.address().port } });
  const { dnsPort } = await proxy.start();
  return (packet) => new Promise((resolve, reject) => {
    sent = [];
    const c = createSocket("udp4");
    const t = setTimeout(() => { c.close(); reject(new Error("no reply")); }, 2000);
    c.once("message", (m) => { clearTimeout(t); c.close(); resolve({ rcode: m[3]! & 15, sent }); });
    c.send(packet, dnsPort, "127.0.0.1");
  });
}

test("DNS: the resolver gets the decided name, type and class, the id, the flags and the EDNS size, and nothing else", async () => {
  const ask = await start();
  const want = Buffer.concat([header(1), question(["example", "com"], 16)]);
  const txt = question(["Example", "COM"], 16);
  expect(await ask(Buffer.concat([header(1), txt]))).toEqual({ rcode: 0, sent: [want] });
  expect((await ask(Buffer.concat([header(1), txt, Buffer.from("free bytes")]))).sent).toEqual([want]);
  expect((await ask(Buffer.concat([header(1), txt, question(["example", "org"])]))).sent).toEqual([want]);
  expect((await ask(Buffer.concat([header(1, 1), txt, OPT]))).sent).toEqual([Buffer.concat([header(1, 1), question(["example", "com"], 16), OPT_SIZE_ONLY])]);
  expect((await ask(Buffer.concat([header(1, 1), txt, question(["example", "org"])]))).sent).toEqual([want]); // not an EDNS record
  expect((await ask(Buffer.concat([header(1, 1), txt, OPT.subarray(0, 4)]))).sent).toEqual([want]); // cut short
});

test("DNS: anything but one plain question is refused and never reaches the resolver", async () => {
  const ask = await start();
  const refused: Record<string, Buffer> = {
    "no question": Buffer.concat([header(0), ok]),
    "two questions": Buffer.concat([header(2), ok, question(["example", "org"])]),
    "a question count over 255": Buffer.concat([Buffer.from([1, 2, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0]), ok]),
    "a reply": Buffer.concat([header(1, 0, 0x8100), ok]),
    "another opcode": Buffer.concat([header(1, 0, 0x2800), ok]),
    "no type": Buffer.concat([header(1), ok.subarray(0, -4)]),
    "half a class": Buffer.concat([header(1), ok.subarray(0, -1)]),
    "a dot in a label": Buffer.concat([header(1), question(["data.example", "com"])]),
    "a space in a label": Buffer.concat([header(1), question([" example", "com"])]),
    "a space at the end": Buffer.concat([header(1), question(["example", "com "])]),
    "a tab in a label": Buffer.concat([header(1), question(["\texample", "com"])]),
    "a no-break space": Buffer.concat([header(1), question(["\xa0example", "com"])]),
    "a control character": Buffer.concat([header(1), question(["a\x7f", "example", "com"])]),
    "a name over 253 characters": Buffer.concat([header(1), question([...Array.from({ length: 5 }, () => "a".repeat(60)), "example", "com"])]),
  };
  for (const [what, packet] of Object.entries(refused)) expect({ what, ...(await ask(packet)) }).toEqual({ what, rcode: 5, sent: [] });
  expect(proxy!.events.every((e) => e.decision.action === "deny")).toBe(true);
});

test("parseDnsQuery reads one question; type and class are kept", () => {
  expect(parseDnsQuery(Buffer.concat([header(1), question(["a", "example", "com"], 65, 3)]))).toEqual({ name: "a.example.com", type: 65, cls: 3, ednsSize: null });
  expect(parseDnsQuery(new Uint8Array(5))).toBeNull();
});

/** Write `send`, collect the reply, and measure the longest pause of this process meanwhile. */
async function exchange(port: number, send: string): Promise<{ reply: string; pause: number }> {
  let reply = "", pause = 0, last = performance.now();
  const iv = setInterval(() => { const n = performance.now(); pause = Math.max(pause, n - last); last = n; }, 5);
  await new Promise<void>((resolve) => {
    const c = connect(port, "127.0.0.1", () => c.write(send));
    c.on("data", (d) => { reply += d.toString("latin1"); });
    c.on("error", () => {});
    c.once("close", () => resolve());
  });
  clearInterval(iv);
  return { reply, pause };
}

test("CONNECT: a line over 8 KiB and a name over 253 characters are refused before any decision", async () => {
  let decided = 0;
  proxy = new EgressProxy({ decide: () => { decided++; return { verdict: "prompt", via: "test" }; } });
  const { httpPort } = await proxy.start();
  const long = await exchange(httpPort, `CONNECT a${".".repeat(60_000)}b:443 HTTP/1.1\r\n\r\n`);
  expect(long.reply).toStartWith("HTTP/1.1 431 ");
  expect(long.pause).toBeLessThan(500);
  const name = (n: number) => { const s = `${"a".repeat(50)}.`.repeat(4); return "b".repeat(n - s.length) + s.slice(0, -1) + "c"; };
  expect(name(253)).toHaveLength(253);
  expect((await exchange(httpPort, `CONNECT ${name(254)}:443 HTTP/1.1\r\n\r\n`)).reply).toStartWith("HTTP/1.1 403 ");
  expect(decided).toBe(0);
  expect(proxy.events.map((e) => e.decision.action)).toEqual(["deny", "deny"]);
  await exchange(httpPort, `CONNECT ${name(253)}.:443 HTTP/1.1\r\n\r\n`);
  expect(decided).toBe(1);
  expect(decideEgress(`${".".repeat(100_000)}b`, () => ({ verdict: "allow", via: "test" })).action).toBe("deny");
});

test("plain HTTP: an address with an authority over 1024 characters is refused before it is read; a long path is not", async () => {
  const seen: string[] = [];
  proxy = new EgressProxy({ decide: (h) => { seen.push(h); return { verdict: "prompt", via: "test" }; } });
  const { httpPort } = await proxy.start();
  const user = (n: number) => `${"u".repeat(n - "@example.com".length)}@example.com`;
  const get = async (rest: string) => (await exchange(httpPort, `GET http:${rest} HTTP/1.1\r\n\r\n`)).reply.slice(9, 12);
  for (const lead of ["//", "///", "//\\"]) {
    for (const end of ["/", "?q=1", "\\x"]) {
      expect([lead, end, await get(lead + user(1025) + end)]).toEqual([lead, end, "431"]);
    }
  }
  expect(seen).toEqual([]);
  expect(proxy.events.every((e) => e.decision.action === "deny" && e.decision.host.length <= 253)).toBe(true);
  expect(await get(`//${user(1024)}/`)).toBe("403");
  expect(await get(`//example.com/${"a".repeat(20_000)}?q=${"b".repeat(20_000)}`)).toBe("403");
  expect(seen).toEqual(["example.com", "example.com"]);
});

test("a refused name is recorded with at most 253 characters, on every channel", async () => {
  const seen: number[] = [];
  proxy = new EgressProxy({ decide: () => ({ verdict: "prompt", via: "test" }), onEvent: (e) => seen.push(e.decision.host.length) });
  const { httpPort, dnsPort } = await proxy.start();
  await exchange(httpPort, `CONNECT ${"a".repeat(5000)}:443 HTTP/1.1\r\n\r\n`);
  await exchange(httpPort, `GET http://${"a".repeat(1000)}/ HTTP/1.1\r\n\r\n`);
  await exchange(httpPort, `GET ftp://${"a".repeat(1000)}/ HTTP/1.1\r\n\r\n`);
  await exchange(httpPort, `GET http://${"a".repeat(70_000)}`); // the head never ends
  await new Promise<void>((resolve) => {
    const c = createSocket("udp4");
    c.once("message", () => { c.close(); resolve(); });
    c.send(Buffer.concat([header(1), question(Array.from({ length: 20 }, () => "a".repeat(60)))]), dnsPort, "127.0.0.1");
  });
  expect(seen).toEqual([253, 253, 253, 0, 253]);
  expect(proxy.events[0]!.decision).toMatchObject({ action: "deny", host: "a".repeat(253), reason: "unparseable-host" });
});
