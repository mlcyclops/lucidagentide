// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/egress_proxy_resolved.test.ts: the proxy judges a name together with the addresses it stands for.
//
// The proxy looks the name up once with its resolver (`resolve`), passes the addresses to the decision, and dials
// exactly those addresses, in order. Its DNS answers leave out the addresses the decision refuses, and SVCB and
// HTTPS questions (types 64, 65) get an empty answer.

import { afterEach, expect, test } from "bun:test";
import { createSocket } from "node:dgram";
import { connect, createServer, type Server } from "node:net";
import { EgressProxy, type DecideFn } from "./egress_proxy.ts";

type Verdict = { verdict: "allow" | "prompt"; via: string; question?: string };
type DecideWithAddresses = (host: string, ctx?: unknown, addresses?: string[]) => Verdict;
type Resolve = (name: string) => Promise<string[]>;

let proxy: EgressProxy | null = null;
const servers: Server[] = [];
afterEach(async () => {
  await proxy?.stop();
  proxy = null;
  for (const s of servers.splice(0)) s.close();
});

function makeProxy(decide: DecideWithAddresses, resolve: Resolve, upstream?: { host: string; port: number }): EgressProxy {
  const opts = { decide: decide as unknown as DecideFn, resolve, ...(upstream && { upstream }) };
  return new EgressProxy(opts);
}

/** A TCP server that answers every connection with `tag` and closes. */
function tagServer(tag: string, host: string, port = 0): Promise<number> {
  return new Promise((res, rej) => {
    const s = createServer((c) => c.once("data", () => c.end(`HTTP/1.1 200 OK\r\nContent-Length: ${tag.length}\r\nConnection: close\r\n\r\n${tag}`)));
    s.once("error", rej);
    s.listen(port, host, () => { servers.push(s); res((s.address() as { port: number }).port); });
  });
}

/** Send `send` to the proxy, then for a CONNECT that succeeds, one request through the tunnel. */
function through(port: number, send: string, timeoutMs = 10_000): Promise<string> {
  return new Promise((res) => {
    let got = "";
    const c = connect(port, "127.0.0.1", () => c.write(send));
    const done = () => { clearTimeout(t); c.destroy(); res(got); };
    const t = setTimeout(done, timeoutMs);
    c.on("data", (d) => {
      got += d.toString("latin1");
      if (/^HTTP\/1\.1 200 Connection Established\r\n.*\r\n\r\n$/s.test(got)) c.write("GET / HTTP/1.1\r\nHost: x\r\n\r\n");
    });
    c.on("close", done);
    c.on("error", done);
  });
}

/** Allows `names` by name; when addresses are given, only when every one is in `good`. */
function decideBy(names: string[], good: (a: string) => boolean, seen: string[][] = []): DecideWithAddresses {
  return (host, _ctx, addresses) => {
    if (addresses) seen.push(addresses);
    const ok = names.includes(host) && (!addresses || addresses.every(good));
    return { verdict: ok ? "allow" : "prompt", via: "host" };
  };
}

test("the dialed address is the checked one when the resolver's answer changes", async () => {
  const port = await tagServer("checked", "127.0.0.1");
  await tagServer("second", "::1", port);
  let calls = 0;
  const seen: string[][] = [];
  proxy = makeProxy(decideBy(["pinned.example.com"], (a) => a === "127.0.0.1", seen), async () => (++calls === 1 ? ["127.0.0.1"] : ["::1"]));
  const ep = await proxy.start();
  const reply = await through(ep.httpPort, `CONNECT pinned.example.com:${port} HTTP/1.1\r\n\r\n`);
  expect(reply).toContain("checked");
  expect(reply).not.toContain("second");
  expect({ calls, seen }).toEqual({ calls: 1, seen: [["127.0.0.1"]] });
});

test("a plain HTTP request goes to the checked address", async () => {
  const port = await tagServer("checked", "127.0.0.1");
  await tagServer("second", "::1", port);
  let calls = 0;
  proxy = makeProxy(decideBy(["pinned.example.com"], (a) => a === "127.0.0.1"), async () => (++calls === 1 ? ["127.0.0.1"] : ["::1"]));
  const ep = await proxy.start();
  const reply = await through(ep.httpPort, `GET http://pinned.example.com:${port}/ HTTP/1.1\r\nHost: pinned.example.com\r\n\r\n`);
  expect(reply).toContain("checked");
  expect(calls).toBe(1);
});

test("the checked addresses are tried in order", async () => {
  const port = await tagServer("second address", "127.0.0.1");
  proxy = makeProxy(decideBy(["pinned.example.com"], (a) => a === "::1" || a === "127.0.0.1"), async () => ["::1", "127.0.0.1"]);
  const ep = await proxy.start();
  expect(await through(ep.httpPort, `CONNECT pinned.example.com:${port} HTTP/1.1\r\n\r\n`)).toContain("second address");
});

test("a name with one refused address is refused and not dialed", async () => {
  const port = await tagServer("dialed", "127.0.0.1");
  proxy = makeProxy(decideBy(["pinned.example.com"], (a) => a === "127.0.0.1"), async () => ["127.0.0.1", "169.254.169.254"]);
  const ep = await proxy.start();
  const reply = await through(ep.httpPort, `CONNECT pinned.example.com:${port} HTTP/1.1\r\n\r\n`);
  expect(reply.startsWith("HTTP/1.1 403")).toBe(true);
  expect(reply).not.toContain("dialed");
});

test("a lookup that does not finish is refused within the time limit", async () => {
  let calls = 0;
  proxy = makeProxy(decideBy(["slow.example.com"], () => true), () => { calls++; return new Promise<string[]>(() => {}); });
  const ep = await proxy.start();
  const started = Date.now();
  const reply = await through(ep.httpPort, "CONNECT slow.example.com:443 HTTP/1.1\r\n\r\n", 12_000);
  expect(calls).toBe(1);
  expect(reply.startsWith("HTTP/1.1 200")).toBe(false);
  expect(reply.length).toBeGreaterThan(0);
  expect(Date.now() - started).toBeLessThan(11_000);
}, 15_000);

test("the reason for a refusal on the local network is in the event", async () => {
  const question = "git.corp.example is at 10.1.2.3 on your local network";
  proxy = makeProxy((_h, _c, addresses) => (addresses ? { verdict: "prompt", via: "host", question } : { verdict: "allow", via: "whitelist" }), async () => ["10.1.2.3"]);
  const ep = await proxy.start();
  await through(ep.httpPort, "CONNECT git.corp.example:443 HTTP/1.1\r\n\r\n", 3000);
  const last = proxy.events.at(-1)?.decision;
  expect(last?.action).toBe("deny");
  expect(last?.reason).toContain(question);
});

test("a decision that needs no address makes no lookup", async () => {
  const port = await tagServer("literal", "127.0.0.1");
  let calls = 0;
  proxy = makeProxy(decideBy(["127.0.0.1"], () => true), async () => { calls++; return ["127.0.0.1"]; });
  const ep = await proxy.start();
  expect(await through(ep.httpPort, `CONNECT 127.0.0.1:${port} HTTP/1.1\r\n\r\n`)).toContain("literal");
  expect((await through(ep.httpPort, "CONNECT refused.example.com:443 HTTP/1.1\r\n\r\n", 3000)).startsWith("HTTP/1.1 403")).toBe(true);
  expect(calls).toBe(0);
});

// ── DNS answers ─────────────────────────────────────────────────────────────────────────────────────

function query(name: string, type: number, id = 0x4242): Buffer {
  const labels = name.split(".").flatMap((l) => [l.length, ...Buffer.from(l)]);
  return Buffer.from([id >> 8, id & 255, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, ...labels, 0, type >> 8, type & 255, 0, 1]);
}

/** An upstream resolver: A answers with `v4`, HTTPS (65) with an ipv4hint of `v4[1]`. Counts questions by type. */
function fakeUpstream(v4: number[][]): Promise<{ port: number; asked: Map<number, number>; close: () => void }> {
  const asked = new Map<number, number>();
  const sock = createSocket("udp4");
  sock.on("message", (msg, r) => {
    let at = 12;
    while (msg[at]) at += msg[at]! + 1;
    const type = msg.readUInt16BE(at + 1);
    asked.set(type, (asked.get(type) ?? 0) + 1);
    const question = msg.subarray(12, at + 5);
    const rr = (t: number, data: number[]) => [0xc0, 12, t >> 8, t & 255, 0, 1, 0, 0, 0, 60, data.length >> 8, data.length & 255, ...data];
    const answers = type === 1 ? v4.map((a) => rr(1, a)) : type === 65 ? [rr(65, [0, 1, 0, 0, 4, 0, 4, ...v4[1]!])] : [];
    const head = [msg[0]!, msg[1]!, 0x81, 0x80, 0, 1, 0, answers.length, 0, 0, 0, 0];
    sock.send(Buffer.from([...head, ...question, ...answers.flat()]), r.port, r.address);
  });
  return new Promise((res) => sock.bind(0, "127.0.0.1", () => res({ port: sock.address().port, asked, close: () => sock.close() })));
}

function ask(port: number, msg: Buffer): Promise<Buffer> {
  return new Promise((res, rej) => {
    const s = createSocket("udp4");
    const t = setTimeout(() => { s.close(); rej(new Error("no DNS reply")); }, 5000);
    s.on("message", (m) => { clearTimeout(t); s.close(); res(m); });
    s.send(msg, port, "127.0.0.1");
  });
}

const META = [169, 254, 169, 254];
const PUBLIC = [93, 184, 215, 14];
const hasBytes = (buf: Buffer, b: number[]) => buf.indexOf(Buffer.from(b)) >= 0;

test("a DNS answer leaves out the addresses that would be refused", async () => {
  const up = await fakeUpstream([PUBLIC, META]);
  try {
    proxy = makeProxy(decideBy(["example.com"], (a) => !a.startsWith("169.254.")), async () => [], { host: "127.0.0.1", port: up.port });
    const ep = await proxy.start();
    const reply = await ask(ep.dnsPort, query("example.com", 1));
    expect({ answers: reply.readUInt16BE(6), public: hasBytes(reply, PUBLIC), metadata: hasBytes(reply, META) })
      .toEqual({ answers: 1, public: true, metadata: false });
  } finally { up.close(); }
});

for (const type of [64, 65]) {
  test(`a type ${type} question gets an empty answer without asking the resolver`, async () => {
    const up = await fakeUpstream([PUBLIC, META]);
    try {
      proxy = makeProxy(decideBy(["example.com"], () => true), async () => [], { host: "127.0.0.1", port: up.port });
      const ep = await proxy.start();
      const reply = await ask(ep.dnsPort, query("example.com", type));
      expect({ rcode: reply[3]! & 15, answers: reply.readUInt16BE(6), metadata: hasBytes(reply, META), asked: up.asked.get(type) ?? 0 })
        .toEqual({ rcode: 0, answers: 0, metadata: false, asked: 0 });
    } finally { up.close(); }
  });
}
