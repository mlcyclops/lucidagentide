// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/kgw_url_fetch.test.ts - P-WORLDS.KG11 (ADR-0716): the grooming URL fetch, with an injected resolver and
// fetch: schemes, credentials, ports, every private range (IPv4 and IPv6), the pinned connection, redirects
// (re-validated and capped), size and type caps, the deadline, and HTML to text.

import { describe, expect, test } from "bun:test";
import { blockedAddress, htmlToText, safeFetchText } from "./kgw_url_fetch.ts";

interface Call { url: string; host: string }

/** A fetch that records where each request went and answers with `answer`. */
function fetcher(answer: (url: URL, n: number, init: RequestInit | undefined) => Response | Promise<Response>) {
  const calls: Call[] = [];
  const f = (async (input: string | URL | Request, init?: RequestInit) => {
    const url = new URL(String(input));
    const headers = (init?.headers ?? {}) as Record<string, string>;
    calls.push({ url: url.toString(), host: headers.host ?? "" });
    return answer(url, calls.length - 1, init);
  }) as unknown as typeof fetch;
  return { calls, f };
}

function dns(map: Record<string, string[]>) {
  const asked: string[] = [];
  const resolve = async (host: string): Promise<string[]> => { asked.push(host); return map[host] ?? []; };
  return { asked, resolve };
}

const PUBLIC = { "example.com": ["93.184.216.34"] };
const html = (body: string, type = "text/html; charset=utf-8"): Response => new Response(body, { status: 200, headers: { "content-type": type } });

describe("URL checks", () => {
  test("only http and https", async () => {
    const { calls, f } = fetcher(() => html("x"));
    for (const u of ["ftp://example.com/", "file:///etc/passwd", "javascript:alert(1)", "data:text/html,hi", "not a url"]) {
      const r = await safeFetchText(u, { fetch: f, resolve: dns(PUBLIC).resolve });
      expect(r.ok).toBe(false);
    }
    expect(calls).toHaveLength(0);
  });

  test("no credentials in the URL", async () => {
    const { calls, f } = fetcher(() => html("x"));
    expect(await safeFetchText("https://user:pw@example.com/", { fetch: f, resolve: dns(PUBLIC).resolve })).toMatchObject({ ok: false });
    expect(await safeFetchText("https://user@example.com/", { fetch: f, resolve: dns(PUBLIC).resolve })).toMatchObject({ ok: false });
    expect(calls).toHaveLength(0);
  });

  test("ports 80 and 443 only", async () => {
    const { calls, f } = fetcher(() => html("<p>ok</p>"));
    expect(await safeFetchText("http://example.com:8080/", { fetch: f, resolve: dns(PUBLIC).resolve })).toMatchObject({ ok: false });
    expect(await safeFetchText("https://example.com:22/", { fetch: f, resolve: dns(PUBLIC).resolve })).toMatchObject({ ok: false });
    expect(calls).toHaveLength(0);
    expect(await safeFetchText("https://example.com:443/a", { fetch: f, resolve: dns(PUBLIC).resolve })).toMatchObject({ ok: true });
    expect(await safeFetchText("http://example.com:443/b", { fetch: f, resolve: dns(PUBLIC).resolve })).toMatchObject({ ok: true });
    expect(await safeFetchText("http://example.com:80/c", { fetch: f, resolve: dns(PUBLIC).resolve })).toMatchObject({ ok: true });
  });
});

describe("addresses", () => {
  const blockedV4 = [
    "0.0.0.0", "0.1.2.3", "127.0.0.1", "127.255.255.254", "10.0.0.1", "10.255.255.255", "172.16.0.1", "172.31.255.255",
    "192.168.0.1", "192.168.255.255", "169.254.169.254", "169.254.0.1", "100.64.0.1", "100.127.255.255", "224.0.0.1",
    "239.255.255.250", "240.0.0.1", "255.255.255.255", "192.0.2.1", "198.18.0.1", "198.51.100.7", "203.0.113.9",
  ];
  const blockedV6 = [
    "::", "::1", "0:0:0:0:0:0:0:1", "fc00::1", "fd12:3456:789a::1", "fe80::1", "fe80::1%eth0", "febf::1", "fec0::1",
    "ff02::1", "ff05::1:3", "::ffff:127.0.0.1", "::ffff:10.0.0.1", "::ffff:192.168.1.1", "::ffff:7f00:1", "::ffff:a9fe:a9fe",
    "64:ff9b::10.0.0.1", "64:ff9b::a00:1", "2002:7f00:1::", "2002:a00:1::1", "::127.0.0.1", "2001::1", "2001:db8::1", "100::1",
    "[::1]",
  ];
  const publicIps = ["93.184.216.34", "8.8.8.8", "1.1.1.1", "172.32.0.1", "172.15.255.255", "100.128.0.1", "100.63.255.255", "192.169.0.1", "2606:4700:4700::1111", "2a00:1450:4001::200e", "::ffff:8.8.8.8", "64:ff9b::808:808", "2002:808:808::1"];

  test("every loopback, private, link-local, CGNAT, multicast, unspecified and reserved address is refused", () => {
    for (const ip of [...blockedV4, ...blockedV6]) expect([ip, blockedAddress(ip)]).toEqual([ip, expect.any(String)]);
  });

  test("public addresses pass", () => {
    for (const ip of publicIps) expect([ip, blockedAddress(ip)]).toEqual([ip, null]);
  });

  test("anything that is not an address is refused", () => {
    for (const s of ["", "example.com", "1.2.3", "256.1.1.1", "1::2::3", "12345::", "::g"]) expect(blockedAddress(s)).not.toBeNull();
  });

  test("a host is refused when ANY of its addresses is private", async () => {
    const { calls, f } = fetcher(() => html("x"));
    const r = await safeFetchText("https://mixed.example/", { fetch: f, resolve: dns({ "mixed.example": ["93.184.216.34", "10.0.0.1"] }).resolve });
    expect(r).toMatchObject({ ok: false });
    if (!r.ok) expect(r.reason).toContain("private");
    expect(calls).toHaveLength(0);
    expect(await safeFetchText("https://v6.example/", { fetch: f, resolve: dns({ "v6.example": ["2606:4700:4700::1111", "fd00::5"] }).resolve })).toMatchObject({ ok: false });
    expect(await safeFetchText("https://nothing.example/", { fetch: f, resolve: dns({}).resolve })).toMatchObject({ ok: false });
  });

  test("an IP literal is checked without asking the resolver", async () => {
    const { calls, f } = fetcher(() => html("x"));
    const d = dns(PUBLIC);
    for (const u of ["http://127.0.0.1/", "http://[::1]/", "http://2130706433/", "http://0x7f.1/", "http://[::ffff:7f00:1]/", "http://169.254.169.254/latest/meta-data/", "http://[fe80::1]/"]) {
      expect([u, (await safeFetchText(u, { fetch: f, resolve: d.resolve })).ok]).toEqual([u, false]);
    }
    expect(d.asked).toHaveLength(0);
    expect(calls).toHaveLength(0);
  });

  test("the request goes to the checked address, with the real host name in the Host header", async () => {
    const { calls, f } = fetcher(() => html("<title>Tides</title><p>Low tide</p>"));
    const r = await safeFetchText("https://example.com/page?q=1", { fetch: f, resolve: dns(PUBLIC).resolve });
    expect(r).toEqual({ ok: true, text: "Low tide", title: "Tides", finalUrl: "https://example.com/page?q=1" });
    expect(calls).toEqual([{ url: "https://93.184.216.34/page?q=1", host: "example.com" }]);
    const v6 = fetcher(() => html("<p>v6</p>"));
    await safeFetchText("http://six.example/", { fetch: v6.f, resolve: dns({ "six.example": ["2606:4700:4700::1111"] }).resolve });
    expect(new URL(v6.calls[0]!.url).hostname).toBe("[2606:4700:4700::1111]");
    expect(v6.calls[0]!.host).toBe("six.example");
  });
});

describe("redirects", () => {
  const hosts = { "example.com": ["93.184.216.34"], "other.example": ["93.184.216.35"], "internal.example": ["10.0.0.5"] };

  test("a redirect is re-validated from scratch: one to an internal host is refused", async () => {
    const { calls, f } = fetcher(() => new Response(null, { status: 302, headers: { location: "http://internal.example/admin" } }));
    const r = await safeFetchText("https://example.com/", { fetch: f, resolve: dns(hosts).resolve });
    expect(r).toMatchObject({ ok: false });
    expect(calls).toHaveLength(1);
    const scheme = fetcher(() => new Response(null, { status: 301, headers: { location: "file:///etc/passwd" } }));
    expect(await safeFetchText("https://example.com/", { fetch: scheme.f, resolve: dns(hosts).resolve })).toMatchObject({ ok: false });
    const literal = fetcher(() => new Response(null, { status: 307, headers: { location: "http://127.0.0.1:80/" } }));
    expect(await safeFetchText("https://example.com/", { fetch: literal.f, resolve: dns(hosts).resolve })).toMatchObject({ ok: false });
  });

  test("relative and cross-host redirects are followed, up to 3", async () => {
    const { calls, f } = fetcher((url, n) => {
      if (n === 0) return new Response(null, { status: 301, headers: { location: "/second" } });
      if (n === 1) return new Response(null, { status: 302, headers: { location: "https://other.example/third" } });
      if (n === 2) return new Response(null, { status: 308, headers: { location: "fourth" } });
      return html(`<p>${url.pathname}</p>`);
    });
    const r = await safeFetchText("https://example.com/first", { fetch: f, resolve: dns(hosts).resolve });
    expect(r).toMatchObject({ ok: true, text: "/fourth", finalUrl: "https://other.example/fourth" });
    expect(calls.map((c) => c.host)).toEqual(["example.com", "example.com", "other.example", "other.example"]);
    expect(new URL(calls[3]!.url).hostname).toBe("93.184.216.35");
  });

  test("a fourth redirect is refused, and so is a redirect without a location", async () => {
    const loop = fetcher((_u, n) => new Response(null, { status: 302, headers: { location: `/hop${n}` } }));
    const r = await safeFetchText("https://example.com/", { fetch: loop.f, resolve: dns(hosts).resolve });
    expect(r).toMatchObject({ ok: false });
    if (!r.ok) expect(r.reason).toContain("more than 3");
    expect(loop.calls).toHaveLength(4);
    const nowhere = fetcher(() => new Response(null, { status: 303 }));
    expect(await safeFetchText("https://example.com/", { fetch: nowhere.f, resolve: dns(hosts).resolve })).toMatchObject({ ok: false });
  });
});

describe("the response", () => {
  const resolve = dns(PUBLIC).resolve;

  test("a body over the size cap is refused, whether declared or streamed", async () => {
    const big = fetcher(() => html("x".repeat(500)));
    const r = await safeFetchText("https://example.com/", { fetch: big.f, resolve, maxBytes: 100 });
    expect(r).toMatchObject({ ok: false });
    if (!r.ok) expect(r.reason).toContain("limit");
    const streamed = fetcher(() => {
      const body = new ReadableStream<Uint8Array>({
        start(c) { for (let i = 0; i < 10; i++) c.enqueue(new Uint8Array(40).fill(120)); c.close(); },
      });
      return new Response(body, { status: 200, headers: { "content-type": "text/plain" } });
    });
    expect(await safeFetchText("https://example.com/", { fetch: streamed.f, resolve, maxBytes: 100 })).toMatchObject({ ok: false });
    expect(await safeFetchText("https://example.com/", { fetch: streamed.f, resolve, maxBytes: 1000 })).toMatchObject({ ok: true });
  });

  test("only HTML, plain text, Markdown and JSON are read", async () => {
    const typed = (type: string | null) => fetcher(() => new Response(new TextEncoder().encode("body"), { status: 200, headers: type ? { "content-type": type } : {} }));
    for (const t of ["image/png", "application/octet-stream", "application/pdf", "text/javascript", null]) {
      const { f } = typed(t);
      expect([t, (await safeFetchText("https://example.com/", { fetch: f, resolve })).ok]).toEqual([t, false]);
    }
    for (const t of ["text/plain; charset=utf-8", "text/markdown", "application/json", "TEXT/HTML"]) {
      const { f } = typed(t);
      expect([t, (await safeFetchText("https://example.com/", { fetch: f, resolve })).ok]).toEqual([t, true]);
    }
  });

  test("a plain-text page is titled by its host and path", async () => {
    const { f } = fetcher(() => html("  line one\r\nline two  ", "text/plain"));
    expect(await safeFetchText("https://example.com/notes.txt", { fetch: f, resolve })).toEqual({ ok: true, text: "line one\nline two", title: "example.com/notes.txt", finalUrl: "https://example.com/notes.txt" });
  });

  test("an error status is refused", async () => {
    const { f } = fetcher(() => new Response("missing", { status: 404, headers: { "content-type": "text/html" } }));
    const r = await safeFetchText("https://example.com/", { fetch: f, resolve });
    expect(r).toMatchObject({ ok: false });
    if (!r.ok) expect(r.reason).toContain("404");
  });

  test("the whole fetch has one deadline, the resolver included", async () => {
    const hang = fetcher((_u, _n, init) => new Promise<Response>((_, reject) => {
      init?.signal?.addEventListener("abort", () => reject(new Error("aborted")));
    }));
    const r = await safeFetchText("https://example.com/", { fetch: hang.f, resolve, timeoutMs: 30 });
    expect(r).toMatchObject({ ok: false });
    if (!r.ok) expect(r.reason).toContain("did not answer within");
    const slowDns = await safeFetchText("https://example.com/", { fetch: hang.f, resolve: () => new Promise<string[]>(() => {}), timeoutMs: 30 });
    expect(slowDns).toMatchObject({ ok: false });
  });

  test("a fetch that throws is a one-line reason, never a throw", async () => {
    const boom = (async () => { throw new Error("connect ECONNREFUSED\nmore"); }) as unknown as typeof fetch;
    const r = await safeFetchText("https://example.com/", { fetch: boom, resolve });
    expect(r).toMatchObject({ ok: false });
    if (!r.ok) expect(r.reason).not.toContain("\n");
  });
});

describe("htmlToText", () => {
  test("strips scripts, styles, comments and tags, decodes entities and collapses whitespace", () => {
    const page = [
      "<!doctype html><html><head><title>Tide &amp; Moon</title><style>p { color: red }</style>",
      "<script>alert('x')</script></head><body>",
      "<!-- hidden note -->",
      "<h1>Low   tide</h1><p>Rocks &lt;and&gt; pools&nbsp;at &#39;dawn&#39; &#x41;nd dusk.</p>",
      "<div>one<br>two</div><noscript>enable js</noscript><script src=x>",
      "</body></html>",
    ].join("\n");
    const r = htmlToText(page);
    expect(r.title).toBe("Tide & Moon");
    expect(r.text).toBe("Low tide\n\nRocks <and> pools at 'dawn' And dusk.\n\none\ntwo");
    expect(r.text).not.toContain("alert");
    expect(r.text).not.toContain("color");
    expect(r.text).not.toContain("hidden note");
    expect(r.text).not.toContain("enable js");
  });

  test("bad numeric entities become a replacement character; unknown names stay", () => {
    expect(htmlToText("<p>&#0; &#xD800; &bogus; &amp;</p>").text).toBe("\ufffd \ufffd &bogus; &");
  });
});
