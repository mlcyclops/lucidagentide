// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/egress_proxy.test.ts — P-SANDBOX.2 (ADR-0166).
//
// Over-tests the security keystone: the subprocess-egress decision (only an explicit `allow` passes;
// prompt / unparseable / thrown-decision all DENY — fail-closed, invariant #3), the DNS wire handling
// (QNAME parse + REFUSED reply that kills a `gethostbyname` exfil), and the live proxy on loopback
// (DNS deny ⇒ REFUSED without touching the upstream; DNS allow ⇒ forwarded; CONNECT deny ⇒ 403;
// CONNECT allow ⇒ tunnelled; absolute-form plain HTTP (ADR-0445) deny ⇒ 403 never dialed, allow ⇒
// forwarded and streamed; kill-the-proxy ⇒ nothing resolves/connects). The decision brain is
// injected so the pure tests never touch disk; the socket tests use only 127.0.0.1.

import { afterEach, expect, test } from "bun:test";
import { createSocket } from "node:dgram";
import { connect as tcpConnect, createServer as createTcpServer, type Server as TcpServer } from "node:net";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer as createHttpServer, type Server as HttpServer, type ServerResponse } from "node:http";
import {
  buildRefusal,
  decideEgress,
  defaultDecide,
  egressBlockAudit,
  EgressProxy,
  ensureEgressProxy,
  hostFromAbsoluteUri,
  normalizeHost,
  parseDnsQuestion,
  stopEgressProxy,
  type DecideFn,
  type ProxyEvent,
} from "./egress_proxy.ts";

// ── the decision keystone (pure, injected brain) ───────────────────────────────────────────────────

const allowOnly = (hosts: string[]): DecideFn => (host) => ({ verdict: hosts.includes(host) ? "allow" : "prompt", via: "test" });

test("only an explicit allow verdict passes — a prompt verdict DENIES (still-prompt heuristics extend to DNS)", () => {
  const decide = allowOnly(["pypi.org"]);
  expect(decideEgress("pypi.org", decide).action).toBe("allow");
  // a foreign-ccTLD / not-approved host comes back as `prompt` from the brain → we cannot prompt a libc
  // call mid-syscall, so it is a REFUSAL (this is exactly the DNS-TXT exfil target).
  const d = decideEgress("s0m3b64.attacker.cn", decide);
  expect(d.action).toBe("deny");
  expect(d.reason).toBe("prompt-not-auto-allowed");
});

test("an unparseable host is DENIED (fail-closed, never resolved)", () => {
  for (const bad of ["", "   ", "has space", "a/b", "\x00"]) {
    const d = decideEgress(bad, allowOnly([]));
    expect(d.action).toBe("deny");
    expect(d.reason).toBe("unparseable-host");
  }
});

test("a decision that THROWS is DENIED (fail-closed — a broken brain never means resolve)", () => {
  const boom: DecideFn = () => { throw new Error("brain down"); };
  const d = decideEgress("pypi.org", boom);
  expect(d.action).toBe("deny");
  expect(d.reason).toBe("decision-error");
  expect(d.via).toBe("fail-closed");
});

test("host is normalized before deciding: port stripped, IPv6 unbracketed, lowercased, root dot dropped", () => {
  expect(normalizeHost("PyPI.org:443")).toBe("pypi.org");
  expect(normalizeHost("[2001:db8::1]:443")).toBe("2001:db8::1");
  expect(normalizeHost("example.com.")).toBe("example.com");
  expect(normalizeHost("Example.COM")).toBe("example.com");
  expect(normalizeHost("bad host")).toBe("");
  expect(normalizeHost("a/b")).toBe("");
  // the decision sees the normalized host, so an allow-list keyed on the bare host matches a host:port target
  expect(decideEgress("pypi.org:443", allowOnly(["pypi.org"])).action).toBe("allow");
});

test("defaultDecide reuses the real egress brain and always returns a well-formed verdict (no throw)", () => {
  const d = decideEgress("localhost", defaultDecide);
  expect(["allow", "deny"]).toContain(d.action);
  expect(d.host).toBe("localhost");
});

// P-POLICY.4 (ADR-0843): the proxy with its default decision, in a child process whose home is an empty temp folder.
test("the default decision follows the network target rules", () => {
  const home = mkdtempSync(join(tmpdir(), "lucid-egress-proxy-"));
  try {
    writeFileSync(join(home, "managed.json"), "{}");
    const deny = [
      "2001:db8::1", "[2001:db8::1]:443", "[::]:80", "[::ffff:203.0.113.9]:443", "::ffff:203.0.113.9", "203.0.113.9:443",
      "example.de.", "example.de..", "example.xn--p1ai", "169.254.169.254:80", "metadata.google.internal.", "[fd00:ec2::254]:80",
      // the name asked for is the name decided on: a target with URL syntax in it is not a host
      "example.com#.example.de", "example.com?.example.de", "example.de@example.com",
    ];
    const allow = ["localhost:3000", "[::1]:3000", "[fd12::5]:443", "10.1.2.3:8080", "build01", "printer.local.", "example.com:443", "example.com."];
    const code = `const { decideEgress } = await import(${JSON.stringify(join(import.meta.dir, "egress_proxy.ts"))});
console.log("RESULT " + JSON.stringify(${JSON.stringify([...deny, ...allow])}.map((h) => [h, decideEgress(h).action])));`;
    const r = Bun.spawnSync([process.execPath, "-e", code], { cwd: home, env: { ...process.env, HOME: home, USERPROFILE: home, LUCID_MANAGED_CONFIG: join(home, "managed.json") } });
    const line = r.stdout.toString().split("\n").find((l) => l.startsWith("RESULT ")) ?? "RESULT null";
    expect(JSON.parse(line.slice(7))).toEqual([...deny.map((h) => [h, "deny"]), ...allow.map((h) => [h, "allow"])]);
  } finally { rmSync(home, { recursive: true, force: true }); }
});

// ── DNS wire format ────────────────────────────────────────────────────────────────────────────────

/** Minimal DNS A-query for `name` (ID 0x1234, RD=1, one question). */
function dnsQuery(name: string, id = 0x1234): Uint8Array {
  const labels = name.split(".").filter(Boolean);
  const body: number[] = [];
  for (const l of labels) { body.push(l.length); for (const ch of l) body.push(ch.charCodeAt(0)); }
  body.push(0, 0, 1, 0, 1); // root, QTYPE=A, QCLASS=IN
  return Uint8Array.from([id >> 8, id & 0xff, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, ...body]);
}

test("parseDnsQuestion reads the QNAME; malformed/truncated → '' (⇒ deny)", () => {
  expect(parseDnsQuestion(dnsQuery("example.com"))).toBe("example.com");
  expect(parseDnsQuestion(dnsQuery("a.b.c.pypi.org"))).toBe("a.b.c.pypi.org");
  expect(parseDnsQuestion(new Uint8Array(5))).toBe(""); // shorter than a header
  expect(parseDnsQuestion(Uint8Array.from([0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0xc0, 0x0c]))).toBe(""); // compression pointer
});

test("buildRefusal echoes the header/question with QR=1, RCODE=5 (REFUSED), zero answers", () => {
  const q = dnsQuery("attacker.cn", 0xbeef);
  const r = buildRefusal(q);
  expect(r[0]).toBe(0xbe); // ID preserved
  expect(r[1]).toBe(0xef);
  expect((r[2]! & 0x80) !== 0).toBe(true); // QR = response
  expect(r[3]! & 0x0f).toBe(5); // RCODE = REFUSED
  expect(r[6]).toBe(0); expect(r[7]).toBe(0); // ANCOUNT = 0
});

test("hostFromAbsoluteUri pulls the host from a proxied absolute-URI request line", () => {
  expect(hostFromAbsoluteUri("GET http://evil.example/path HTTP/1.1")).toBe("evil.example");
  expect(hostFromAbsoluteUri("GET /relative HTTP/1.1")).toBe("");
});

// ── P-SANDBOX.3 audit fields (the block → SecurityEvent mapping) ─────────────────────────────────────

test("egressBlockAudit maps a DENY to audit fields per channel; an ALLOW → null (audit records refusals)", () => {
  const deny = (channel: "dns" | "connect", host: string): ProxyEvent => ({ channel, decision: { action: "deny", host, reason: "prompt-not-auto-allowed", via: "allow-all" } });
  const dns = egressBlockAudit(deny("dns", "attacker.cn"));
  expect(dns).toEqual({ type: "dns_query_blocked", tool: "subprocess-dns", host: "attacker.cn", reason: "subprocess DNS to attacker.cn denied (prompt-not-auto-allowed)" });
  const con = egressBlockAudit(deny("connect", "evil.example"));
  expect(con?.type).toBe("subprocess_egress_blocked");
  expect(con?.tool).toBe("subprocess-connect");
  expect(egressBlockAudit({ channel: "dns", decision: { action: "allow", host: "pypi.org", reason: "allowed", via: "whitelist" } })).toBeNull();
});

// ── the live proxy on loopback ───────────────────────────────────────────────────────────────────────

let proxy: EgressProxy | null = null;
const servers: TcpServer[] = [];
afterEach(async () => {
  if (proxy) { await proxy.stop(); proxy = null; }
  for (const s of servers.splice(0)) await new Promise<void>((r) => s.close(() => r()));
});

/** Send one UDP datagram and resolve with the first reply (or reject on timeout). */
function udpRoundTrip(port: number, msg: Uint8Array, timeoutMs = 2000): Promise<Buffer> {
  return new Promise((resolve, reject) => {
    const c = createSocket("udp4");
    const t = setTimeout(() => { c.close(); reject(new Error("udp timeout")); }, timeoutMs);
    c.once("message", (m) => { clearTimeout(t); c.close(); resolve(m); });
    c.once("error", (e) => { clearTimeout(t); reject(e); });
    c.send(msg, port, "127.0.0.1");
  });
}

test("DNS: a DENIED query gets REFUSED and the upstream is NEVER contacted", async () => {
  let upstreamHits = 0;
  const upstream = createSocket("udp4");
  await new Promise<void>((r) => upstream.bind(0, "127.0.0.1", () => r()));
  upstream.on("message", () => { upstreamHits++; });
  const upstreamPort = upstream.address().port;

  proxy = new EgressProxy({ decide: allowOnly([]), upstream: { host: "127.0.0.1", port: upstreamPort } });
  const ep = await proxy.start();
  const reply = await udpRoundTrip(ep.dnsPort, dnsQuery("secret.attacker.cn"));
  expect(reply[3]! & 0x0f).toBe(5); // REFUSED
  await new Promise((r) => setTimeout(r, 100));
  expect(upstreamHits).toBe(0); // exfil channel never reached the real resolver
  expect(proxy.events.at(-1)?.decision.action).toBe("deny");
  upstream.close();
});

test("DNS: an HTTPS question for a refused name gets an empty answer too", async () => {
  proxy = new EgressProxy({ decide: allowOnly([]) });
  const ep = await proxy.start();
  const q = dnsQuery("example.org");
  q[q.length - 3] = 65; // QTYPE=HTTPS
  const reply = await udpRoundTrip(ep.dnsPort, q);
  expect({ rcode: reply[3]! & 15, answers: reply.readUInt16BE(6) }).toEqual({ rcode: 0, answers: 0 });
  expect(proxy.events.at(-1)?.decision.action).toBe("deny");
});

test("DNS: an ALLOWED query is forwarded to the upstream and its answer relayed back", async () => {
  const upstream = createSocket("udp4");
  await new Promise<void>((r) => upstream.bind(0, "127.0.0.1", () => r()));
  const question = [4, ...Buffer.from("pypi"), 3, ...Buffer.from("org"), 0, 0, 1, 0, 1];
  const marker = Uint8Array.from([0x12, 0x34, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0, ...question, 0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 93, 184, 215, 14]);
  upstream.on("message", (m, rinfo) => { marker[0] = m[0]!; marker[1] = m[1]!; upstream.send(marker, rinfo.port, rinfo.address); });
  const upstreamPort = upstream.address().port;

  proxy = new EgressProxy({ decide: allowOnly(["pypi.org"]), upstream: { host: "127.0.0.1", port: upstreamPort } });
  const ep = await proxy.start();
  const reply = await udpRoundTrip(ep.dnsPort, dnsQuery("pypi.org"));
  expect(Uint8Array.from(reply)).toEqual(marker);
  expect(proxy.events.at(-1)?.decision.action).toBe("allow");
  upstream.close();
});

/** Read the first chunk a TCP peer sends after we write `send`. */
function connectExpect(port: number, send: string, timeoutMs = 2000): Promise<string> {
  return new Promise((resolve, reject) => {
    const s = tcpConnect({ host: "127.0.0.1", port }, () => s.write(send));
    const t = setTimeout(() => { s.destroy(); reject(new Error("tcp timeout")); }, timeoutMs);
    s.once("data", (d) => { clearTimeout(t); const out = d.toString("latin1"); s.destroy(); resolve(out); });
    s.once("error", (e) => { clearTimeout(t); reject(e); });
  });
}

test("CONNECT: a DENIED target is refused with 403, no tunnel opened", async () => {
  proxy = new EgressProxy({ decide: allowOnly([]) });
  const ep = await proxy.start();
  const resp = await connectExpect(ep.httpPort, "CONNECT evil.cn:443 HTTP/1.1\r\n\r\n");
  expect(resp).toContain("403 Forbidden");
  expect(proxy.events.at(-1)?.decision.action).toBe("deny");
});

/** Write `send` to the proxy and collect every byte until the proxy closes the connection. */
function exchange(port: number, send: string, onData?: (soFar: string) => void): Promise<string> {
  const { promise, resolve, reject } = Promise.withResolvers<string>();
  const s = tcpConnect({ host: "127.0.0.1", port }, () => s.write(send));
  let buf = "";
  s.on("data", (d) => { buf += d.toString("latin1"); onData?.(buf); });
  s.once("close", () => resolve(buf));
  s.once("error", reject);
  return promise;
}

/** Listen on an ephemeral loopback port; resolves with the bound port. */
function listen(srv: TcpServer | HttpServer): Promise<number> {
  const { promise, resolve } = Promise.withResolvers<number>();
  srv.listen(0, "127.0.0.1", () => {
    const addr = srv.address();
    resolve(typeof addr === "object" && addr ? addr.port : 0);
  });
  return promise;
}

/** A TCP listener that records every accepted dial: the listener-level proof a denied target was never
 *  contacted. `sentinel()` makes one dial of our own and resolves once it is accepted; accepts are FIFO, so
 *  any earlier dial by the proxy would already be counted by then (no sleep, no guessed delay). */
async function countingListener(): Promise<{ port: number; dials: () => number; sentinel: () => Promise<void> }> {
  let n = 0;
  let onAccept: (() => void) | null = null;
  const srv = createTcpServer((sock) => { n++; sock.destroy(); onAccept?.(); });
  servers.push(srv);
  const port = await listen(srv);
  const sentinel = () => {
    const { promise, resolve } = Promise.withResolvers<void>();
    onAccept = resolve;
    tcpConnect({ host: "127.0.0.1", port }).on("error", () => {});
    return promise;
  };
  return { port, dials: () => n, sentinel };
}

test("HTTP forward: origin-form (or any non-http absolute form) is refused 400 and logged as a deny (fail-closed)", async () => {
  proxy = new EgressProxy({ decide: allowOnly(["127.0.0.1"]) });
  const ep = await proxy.start();
  for (const req of ["GET /relative HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", "GET ftp://127.0.0.1/x HTTP/1.1\r\n\r\n", "BREW http://[nope HTTP/1.1\r\n\r\n"]) {
    const resp = await exchange(ep.httpPort, req);
    expect(resp).toStartWith("HTTP/1.1 400 Bad Request");
    expect(resp).toContain("only CONNECT tunnels and absolute-form http:// requests are mediated");
    expect(proxy.events.at(-1)).toMatchObject({ channel: "connect", decision: { action: "deny", reason: "unsupported-request" } });
  }
  const huge = await exchange(ep.httpPort, `GET http://127.0.0.1/ HTTP/1.1\r\nX-Pad: ${"a".repeat(70_000)}`); // head never ends
  expect(huge).toStartWith("HTTP/1.1 431");
});

test("HTTP forward: a DENIED (or undecidable) absolute-form target gets the CONNECT 403 and is NEVER dialed", async () => {
  const dest = await countingListener();
  const brains: DecideFn[] = [allowOnly([]), () => { throw new Error("brain down"); }];
  for (const decide of brains) {
    proxy = new EgressProxy({ decide });
    const ep = await proxy.start();
    const resp = await exchange(ep.httpPort, `GET http://127.0.0.1:${dest.port}/v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n`);
    expect(resp).toStartWith("HTTP/1.1 403 Forbidden");
    expect(resp).toContain("127.0.0.1 denied");
    expect(proxy.events.at(-1)).toMatchObject({ channel: "connect", decision: { action: "deny", host: "127.0.0.1" } });
    await proxy.stop();
    proxy = null;
  }
  await dest.sentinel();
  expect(dest.dials()).toBe(1); // only our own sentinel: the proxy never dialed the denied target
});

test("HTTP forward: an ALLOWED absolute-form GET streams a chunked response end-to-end, unbuffered", async () => {
  let seen: Record<string, unknown> = {};
  let streaming: ServerResponse | null = null;
  const srv = createHttpServer((req, res) => {
    seen = { url: req.url, host: req.headers.host, connection: req.headers.connection, proxyConn: req.headers["proxy-connection"] };
    res.writeHead(200, { "content-type": "text/event-stream" }); // no content-length ⇒ chunked
    res.write("data: FIRST\n\n");
    streaming = res;
  });
  const port = await listen(srv);
  proxy = new EgressProxy({ decide: allowOnly(["127.0.0.1"]) });
  const ep = await proxy.start();
  let released = false;
  const resp = await exchange(ep.httpPort, `GET http://127.0.0.1:${port}/api/chat?stream=1 HTTP/1.1\r\nHost: wrong\r\nProxy-Connection: keep-alive\r\n\r\n`, (soFar) => {
    // SECOND is only sent after FIRST reached the client: a buffering proxy would deadlock here and time out.
    if (!released && soFar.includes("data: FIRST")) { released = true; streaming?.end("data: SECOND\n\n"); }
  });
  srv.close();
  expect(resp).toStartWith("HTTP/1.1 200 OK");
  expect(resp.toLowerCase()).toContain("transfer-encoding: chunked");
  expect(resp).toContain("data: FIRST");
  expect(resp).toContain("data: SECOND");
  expect(seen).toEqual({ url: "/api/chat?stream=1", host: `127.0.0.1:${port}`, connection: "close", proxyConn: undefined });
  expect(proxy.events.at(-1)).toMatchObject({ channel: "connect", decision: { action: "allow", host: "127.0.0.1" } });
});

test("HTTP forward: an allowed POST body (the model-request shape) reaches the upstream intact", async () => {
  const body = JSON.stringify({ model: "llama3", messages: [{ role: "user", content: "x".repeat(200_000) }] });
  let got = "";
  const srv = createHttpServer((req, res) => {
    req.setEncoding("latin1");
    req.on("data", (c) => (got += c));
    req.on("end", () => res.end(`len=${got.length}`));
  });
  const port = await listen(srv);
  proxy = new EgressProxy({ decide: allowOnly(["127.0.0.1"]) });
  const ep = await proxy.start();
  const resp = await exchange(ep.httpPort, `POST http://127.0.0.1:${port}/api/chat HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: ${body.length}\r\n\r\n${body}`);
  srv.close();
  expect(resp).toContain(`len=${body.length}`);
  expect(got).toBe(body);
});

test("HTTP forward: an allowed target that refuses the dial gets 502, never a silent pass", async () => {
  const dead = createTcpServer();
  const deadPort = await listen(dead);
  const closed = Promise.withResolvers<void>();
  dead.close(() => closed.resolve()); // free the port: nothing listens there now
  await closed.promise;
  proxy = new EgressProxy({ decide: allowOnly(["127.0.0.1"]) });
  const ep = await proxy.start();
  expect(await exchange(ep.httpPort, `GET http://127.0.0.1:${deadPort}/ HTTP/1.1\r\n\r\n`)).toStartWith("HTTP/1.1 502 Bad Gateway");
});

test("CONNECT: an ALLOWED target tunnels through to the destination (200 + relayed bytes)", async () => {
  // a fake destination that greets on connect
  const dest = createTcpServer((sock) => sock.write("UPSTREAM_HELLO"));
  servers.push(dest);
  const destPort = await new Promise<number>((r) => dest.listen(0, "127.0.0.1", () => r((dest.address() as { port: number }).port)));

  proxy = new EgressProxy({ decide: allowOnly(["127.0.0.1"]) });
  const ep = await proxy.start();
  const got = await new Promise<string>((resolve, reject) => {
    const s = tcpConnect({ host: "127.0.0.1", port: ep.httpPort }, () => s.write(`CONNECT 127.0.0.1:${destPort} HTTP/1.1\r\n\r\n`));
    let buf = "";
    const t = setTimeout(() => { s.destroy(); reject(new Error("tunnel timeout")); }, 3000);
    s.on("data", (d) => { buf += d.toString("latin1"); if (buf.includes("UPSTREAM_HELLO")) { clearTimeout(t); s.destroy(); resolve(buf); } });
    s.once("error", (e) => { clearTimeout(t); reject(e); });
  });
  expect(got).toContain("200 Connection Established");
  expect(got).toContain("UPSTREAM_HELLO");
});

test("kill-the-proxy: after stop() the endpoint is gone and nothing resolves or connects (fail-closed)", async () => {
  proxy = new EgressProxy({ decide: allowOnly(["pypi.org"]) });
  const ep = await proxy.start();
  expect(proxy.running()).toBe(true);
  await proxy.stop();
  expect(proxy.running()).toBe(false);
  expect(proxy.endpoint()).toBeNull();
  await expect(udpRoundTrip(ep.dnsPort, dnsQuery("pypi.org"), 400)).rejects.toThrow(); // no resolver answers
  await expect(connectExpect(ep.httpPort, "CONNECT pypi.org:443 HTTP/1.1\r\n\r\n", 400)).rejects.toThrow();
  await expect(connectExpect(ep.httpPort, "GET http://pypi.org/simple/ HTTP/1.1\r\n\r\n", 400)).rejects.toThrow(); // plain HTTP dies with it
  proxy = null; // already stopped
});

test("the shared singleton starts once and exposes a loopback endpoint; stop clears it", async () => {
  const ep1 = await ensureEgressProxy();
  const ep2 = await ensureEgressProxy();
  expect(ep1).not.toBeNull();
  expect(ep2).toEqual(ep1); // idempotent — same running instance
  expect(ep1!.host).toBe("127.0.0.1");
  expect(ep1!.httpProxyUrl).toBe(`http://127.0.0.1:${ep1!.httpPort}`);
  await stopEgressProxy();
  const ep3 = await ensureEgressProxy(); // comes back up fresh
  expect(ep3).not.toBeNull();
  await stopEgressProxy();
});

test("P-SANDBOX.21 (ADR-0826 amendment 2): lanes starting together share one proxy, and a failed start releases what it bound", async () => {
  const [a, b, c] = await Promise.all([ensureEgressProxy(), ensureEgressProxy(), ensureEgressProxy()]);
  expect(a).not.toBeNull();
  expect(b).toEqual(a);
  expect(c).toEqual(a);
  await stopEgressProxy();

  // A free UDP port for the DNS listener, and a TCP port someone else holds for the HTTP one.
  const udpBound = async (port: number): Promise<number> => {
    const sock = createSocket("udp4");
    const bound = Promise.withResolvers<void>();
    sock.once("error", bound.reject);
    sock.bind(port, "127.0.0.1", () => bound.resolve());
    await bound.promise;
    const got = sock.address().port;
    const closed = Promise.withResolvers<void>();
    sock.close(() => closed.resolve());
    await closed.promise;
    return got;
  };
  const dnsPort = await udpBound(0);
  const holder = createTcpServer();
  const listening = Promise.withResolvers<void>();
  holder.listen(0, "127.0.0.1", () => listening.resolve());
  await listening.promise;
  const addr = holder.address();
  const httpPort = addr && typeof addr === "object" ? addr.port : 0;
  try {
    expect(await ensureEgressProxy({ dnsPort, httpPort })).toBeNull();
    // The DNS listener the failed start bound is closed: its port can be bound again.
    expect(await udpBound(dnsPort)).toBe(dnsPort);
    // And the next start is not wedged behind the failed one.
    expect(await ensureEgressProxy()).not.toBeNull();
  } finally {
    await stopEgressProxy();
    const closed = Promise.withResolvers<void>();
    holder.close(() => closed.resolve());
    await closed.promise;
  }
});
