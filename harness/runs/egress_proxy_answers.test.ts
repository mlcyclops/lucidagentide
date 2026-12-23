// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/egress_proxy_answers.test.ts: what the proxy tells a child. A refusal says "not allowed" without the
// address (the event keeps it); DNS answers carry no SVCB or HTTPS record and fit the size the client offered.

import { afterEach, expect, test } from "bun:test";
import { createSocket } from "node:dgram";
import { connect } from "node:net";
import { EgressProxy, type DecideFn } from "./egress_proxy.ts";

let proxy: EgressProxy | null = null;
afterEach(async () => { await proxy?.stop(); proxy = null; });

function send(port: number, text: string, ms = 5000): Promise<string> {
  return new Promise((res) => {
    let got = "";
    const c = connect(port, "127.0.0.1", () => c.write(text));
    const t = setTimeout(() => { c.destroy(); res(got); }, ms);
    c.on("data", (d) => { got += d.toString("latin1"); });
    c.on("close", () => { clearTimeout(t); res(got); });
    c.on("error", () => { clearTimeout(t); res(got); });
  });
}

const allowNamesOnly: DecideFn = (host, _ctx, addresses) =>
  addresses ? { verdict: "prompt", via: "host", question: `${host} is at ${addresses[0]} on your local network` } : { verdict: "allow", via: "whitelist" };

test("a refusal tells the child the name, not the address; the event keeps the address", async () => {
  proxy = new EgressProxy({ decide: allowNamesOnly, resolve: async () => ["10.1.2.3"] });
  const ep = await proxy.start();
  const reply = await send(ep.httpPort, "CONNECT git.corp.example:443 HTTP/1.1\r\n\r\n");
  expect(reply.startsWith("HTTP/1.1 403")).toBe(true);
  expect(reply).toContain("git.corp.example");
  expect(reply).not.toContain("10.1.2.3");
  expect(proxy.events.at(-1)?.decision.reason).toContain("10.1.2.3");
});

test("a resolver that answers something other than a list is refused at once", async () => {
  proxy = new EgressProxy({ decide: () => ({ verdict: "allow", via: "whitelist" }), resolve: (async () => "10.1.2.3") as unknown as (n: string) => Promise<string[]> });
  const ep = await proxy.start();
  const started = Date.now();
  expect((await send(ep.httpPort, "CONNECT git.corp.example:443 HTTP/1.1\r\n\r\n")).startsWith("HTTP/1.1 403")).toBe(true);
  expect(Date.now() - started).toBeLessThan(3000);
});

// ── DNS ─────────────────────────────────────────────────────────────────────────────────────────────

const NAME = [7, ...Buffer.from("example"), 3, ...Buffer.from("com"), 0];
const query = (type: number, edns = 0): Buffer => Buffer.from([0x42, 0x42, 1, 0, 0, 1, 0, 0, 0, 0, 0, edns ? 1 : 0, ...NAME, type >> 8, type & 255, 0, 1,
  ...(edns ? [0, 0, 41, edns >> 8, edns & 255, 0, 0, 0, 0, 0, 0] : [])]);
const rr = (type: number, data: number[]) => [0xc0, 12, type >> 8, type & 255, 0, 1, 0, 0, 0, 60, data.length >> 8, data.length & 255, ...data];

/** An upstream that answers every question with `records`; counts the questions it got. */
function upstream(records: number[][]): Promise<{ port: number; asked: number[]; close: () => void }> {
  const asked: number[] = [];
  const sock = createSocket("udp4");
  sock.on("message", (msg, r) => {
    let at = 12;
    while (msg[at]) at += msg[at]! + 1;
    asked.push(msg.readUInt16BE(at + 1));
    const head = [msg[0]!, msg[1]!, 0x81, 0x80, 0, 1, records.length >> 8, records.length & 255, 0, 0, 0, 0];
    sock.send(Buffer.from([...head, ...msg.subarray(12, at + 5), ...records.flat()]), r.port, r.address);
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

const allowAll: DecideFn = () => ({ verdict: "allow", via: "allow-all" });

test("an HTTPS record inside an answer is left out", async () => {
  const up = await upstream([rr(1, [93, 184, 215, 14]), rr(65, [0, 1, 0, 0, 4, 0, 4, 10, 1, 2, 3])]);
  try {
    proxy = new EgressProxy({ decide: allowAll, upstream: { host: "127.0.0.1", port: up.port } });
    const ep = await proxy.start();
    const reply = await ask(ep.dnsPort, query(1));
    expect({ answers: reply.readUInt16BE(6), hint: reply.indexOf(Buffer.from([10, 1, 2, 3])) >= 0 }).toEqual({ answers: 1, hint: false });
  } finally { up.close(); }
});

test("a question for every record type gets an empty answer without asking the resolver", async () => {
  const up = await upstream([rr(1, [93, 184, 215, 14])]);
  try {
    proxy = new EgressProxy({ decide: allowAll, upstream: { host: "127.0.0.1", port: up.port } });
    const ep = await proxy.start();
    const reply = await ask(ep.dnsPort, query(255));
    expect({ rcode: reply[3]! & 15, answers: reply.readUInt16BE(6), asked: up.asked }).toEqual({ rcode: 0, answers: 0, asked: [] });
  } finally { up.close(); }
});

test("a rewritten answer fits in 512 bytes for a client that offered no more, and says when it was cut", async () => {
  const many = Array.from({ length: 61 }, (_, i) => rr(1, [93, 184, 215, i + 1]));
  const up = await upstream(many);
  try {
    // One address is refused, so the answer is rewritten.
    proxy = new EgressProxy({ decide: (_h, _c, a) => ({ verdict: !a || a[0] !== "93.184.215.61" ? "allow" : "prompt", via: "host" }), upstream: { host: "127.0.0.1", port: up.port } });
    const ep = await proxy.start();
    const small = await ask(ep.dnsPort, query(1));
    expect({ size: small.length <= 512, cut: (small[2]! & 2) === 2, some: small.readUInt16BE(6) > 0 }).toEqual({ size: true, cut: true, some: true });
    const big = await ask(ep.dnsPort, query(1, 4096));
    expect({ answers: big.readUInt16BE(6), cut: (big[2]! & 2) === 2 }).toEqual({ answers: 60, cut: false });
  } finally { up.close(); }
});

test("an answer with nothing left out is relayed as the resolver wrote it", async () => {
  const target = [1, ...Buffer.from("a"), 1, ...Buffer.from("b"), 7, ...Buffer.from("example"), 3, ...Buffer.from("net"), 0];
  const cname = rr(5, target); // its data starts at offset 41 of the answer
  const many = Array.from({ length: 25 }, (_, i) => [0xc0, 41, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 93, 184, 215, i + 1]);
  const up = await upstream([cname, ...many]);
  try {
    proxy = new EgressProxy({ decide: allowAll, upstream: { host: "127.0.0.1", port: up.port } });
    const ep = await proxy.start();
    const reply = await ask(ep.dnsPort, query(1));
    expect({ answers: reply.readUInt16BE(6), cut: (reply[2]! & 2) === 2, size: reply.length }).toEqual({ answers: 26, cut: false, size: 12 + 17 + 29 + 400 });
  } finally { up.close(); }
});

test("a client that offers less than 512 bytes gets up to 512", async () => {
  const up = await upstream(Array.from({ length: 20 }, (_, i) => rr(1, [93, 184, 215, i + 1])));
  try {
    proxy = new EgressProxy({ decide: (_h, _c, a) => ({ verdict: !a || a[0] !== "93.184.215.20" ? "allow" : "prompt", via: "host" }), upstream: { host: "127.0.0.1", port: up.port } });
    const ep = await proxy.start();
    const reply = await ask(ep.dnsPort, query(1, 100));
    expect({ answers: reply.readUInt16BE(6), cut: (reply[2]! & 2) === 2 }).toEqual({ answers: 19, cut: false });
  } finally { up.close(); }
});
