// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Regenerates tests/fixtures/differential.json from the original TS modules.
// Run from the repo root: bun native/crates/lucid-skills/diff/gen.ts
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { GUIDE_FILES } from "../../../../desktop/guides_manifest.ts";
import { blockedAddress, htmlToText, safeFetchText } from "../../../../desktop/kgw_url_fetch.ts";
import { pluginMcpServers, removePluginMcp, setPluginMcp, type PluginMcpServer } from "../../../../desktop/plugins/mcp.ts";
import { pluginOrigin } from "../../../../desktop/plugins/ports.ts";
import { kgwCases } from "./cases_kgw_assets.ts";
import { skillPublishCases } from "./cases_skill_publish.ts";

// ---- guides_manifest ----
const guideIds = [
  ...Object.keys(GUIDE_FILES),
  "", "Choosing", " choosing", "google ", "unknown", "__proto__", "constructor", "toString", "hasOwnProperty", "valueOf",
  "gemini", "\u00e9lan", "openai\n", "OPENAI",
];
// TS reads GUIDE_FILES[id]; the inherited Object.prototype members are not strings, so they count as absent.
const guideFile = (id: string): string | null => {
  const v: unknown = GUIDE_FILES[id];
  return typeof v === "string" ? v : null;
};
const guides = {
  entries: Object.entries(GUIDE_FILES),
  cases: guideIds.map((id) => ({ id, out: guideFile(id) })),
};

// ---- ports ----
const originInputs = [
  "http://localhost:47100", "http://localhost:47100/", "http://127.0.0.1:47899/x?y=1#z", "http://localhost:47099/", "http://localhost:47900/",
  "http://localhost/", "http://localhost:80/", "https://localhost:47100/", "http://example.com:47100/", "http://LOCALHOST:47500/path",
  "http://[::1]:47100/", "http://user:pw@localhost:47100/", "http://localhost:047100/", "http://localhost:47100.5/", "not a url", "",
  "ftp://localhost:47100/", "http://127.0.0.1:47100", "http://0.0.0.0:47100/", "http://127.1:47100/", "http://2130706433:47100/",
  "http://localhost.:47100/", "HTTP://localhost:47500", "http://localhost:65536/", "http://localhost:0/", "//localhost:47100/",
];
const ports = { cases: originInputs.map((url) => ({ url, out: pluginOrigin(url) })) };

// ---- mcp ----
type Op = { op: "set"; id: string; server: PluginMcpServer } | { op: "remove"; id: string };
const srv = (name: string, extra: Partial<PluginMcpServer> = {}): PluginMcpServer => ({ name, command: `bin-${name}`, args: [], env: [], ...extra });
const set = (id: string, extra: Partial<PluginMcpServer> = {}): Op => ({ op: "set", id, server: srv(id, extra) });
const rm = (id: string): Op => ({ op: "remove", id });
const mcpScenarios: Record<string, Op[]> = {
  empty: [],
  one: [set("a")],
  sorted_input: [set("a"), set("b"), set("c")],
  reverse_input: [set("c"), set("b"), set("a")],
  replace_same_id: [set("a", { command: "one" }), set("b"), set("a", { command: "two", args: ["--x"], env: [{ name: "K", value: "V" }] })],
  remove_present: [set("a"), set("b"), rm("a")],
  remove_missing: [rm("nope"), set("a"), rm("nope")],
  remove_twice: [set("a"), rm("a"), rm("a")],
  remove_then_readd: [set("b"), rm("b"), set("a"), set("b", { command: "again" })],
  digits: [set("a2"), set("a10"), set("a1")],
  hyphen: [set("a-b"), set("ab"), set("a_b")],
  dotted: [set("x.y"), set("x"), set("x.a")],
  mixed_case: [set("B"), set("a")],
  mixed_case_2: [set("Zeta"), set("alpha"), set("Beta"), set("gamma")],
  accent: [set("\u00e9"), set("f"), set("e")],
  empty_id: [set(""), set("a"), rm("")],
  unicode_names: [set("plugin-\u65e5\u672c"), set("plugin-abc")],
};
const mcp = Object.entries(mcpScenarios).map(([name, ops]) => {
  const removes: boolean[] = [];
  const registered = new Set<string>();
  for (const o of ops) {
    if (o.op === "set") { setPluginMcp(o.id, o.server); registered.add(o.id); }
    else removes.push(removePluginMcp(o.id));
  }
  const servers = pluginMcpServers();
  for (const id of registered) removePluginMcp(id); // module-global map: reset for the next scenario
  // Rust sorts ids bytewise (JS default sort is UTF-16 code units; the same for these ids). TS used localeCompare.
  const alive = new Map<string, PluginMcpServer>();
  for (const o of ops) { if (o.op === "set") alive.set(o.id, o.server); else alive.delete(o.id); }
  const byteOrder = [...alive.entries()].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)).map(([, s]) => s);
  const divergent = JSON.stringify(byteOrder) !== JSON.stringify(servers);
  return { name, ops, removes, servers, byteOrder, divergent };
});

// ---- kgw_url_fetch: blockedAddress, htmlToText ----
const addrs = [
  "0.0.0.0", "127.0.0.1", "10.1.2.3", "172.16.0.1", "172.31.255.255", "172.32.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "100.128.0.1",
  "224.0.0.1", "240.0.0.1", "255.255.255.255", "192.0.0.1", "192.0.2.1", "198.18.0.1", "198.19.255.255", "198.51.100.7", "203.0.113.9", "8.8.8.8",
  "1.2.3.4", "010.1.1.1", "8.8.8.8\n", " 8.8.8.8", "1.2.3", "1.2.3.4.5", "256.1.1.1", "999.1.1.1", "1.2.3.-4", "\u0661.2.3.4", "",
  "example.com", "localhost", "::", "::1", "0:0:0:0:0:0:0:0", "::2", "fc00::1", "fdff::1", "fe00::1", "fe80::1", "fe80::1%eth0", "fe80::1%", "febf::1",
  "fec0::1", "feff::1", "ff02::1", "::ffff:127.0.0.1", "::ffff:8.8.8.8", "::FFFF:7F00:1", "::ffff:1.2.3", "::ffff:1.2.3.4.5", "::ffff:0:0", "::127.0.0.1",
  "::8.8.8.8", "64:ff9b::10.0.0.1", "64:ff9b::808:808", "64:ff9b:1::1", "2002:7f00:1::", "2002:808:808::1", "2001::1", "2001:0:1::1", "2001:db8::1",
  "2001:4860:4860::8888", "100::1", "100:0:0:1::1", "2606:4700:4700::1111", "[::1]", "[2606:4700:4700::1111]", "[", "[::1", "::1]", "1:2:3:4:5:6:7:8",
  "1:2:3:4:5:6:7::", "::1:2:3:4:5:6:7", "1:2:3:4:5:6:7:8:9", "1::2::3", "12345::", "::g", ":::", ":", "1:2", "g::1", "::0001", "0:0:0:0:0:0:0:00001", "::ffff:0:10.1.2.3", "::ffff:0:a9fe:a9fe", "64:ff9b:1::a01:203",
];
const blocked = addrs.map((ip) => ({ ip, out: blockedAddress(ip) }));

const htmls = [
  "", "plain text", "<p>hi</p>", "<title>T</title>", "<TITLE>Up &amp; Down</TITLE><p>x</p>", "<title>a <b>b</b> c</title>body",
  "<title>never closed", "<head><title>t</title></head><body>b</body>", "<script>x</script>after", "<script>unclosed", "<style>a{}</style>text<style>b",
  "<!-- c --><p>x</p>", "<!-- unclosed comment <p>x</p>", "a<br>b<br/>c<BR >d", "<p>a</p><p>b</p><p>c</p>", "<div>a</div>\n\n\n\n<div>b</div>",
  "<ul><li>one</li><li>two</li></ul>", "<table><tr><td>a</td><td>b</td></tr></table>", "<pre>  keep   spaces\n  here </pre>", "a   b \t c\u00a0d",
  "&amp;&lt;&gt;&quot;&apos;&nbsp;&copy;&reg;&trade;&hellip;&mdash;&ndash;&lsquo;&rsquo;&ldquo;&rdquo;&laquo;&raquo;&middot;&bull;&deg;&times;",
  "&AMP; &Amp; &LT;", "&#65;&#x41;&#X41;&#0;&#x0;&#xD800;&#xDFFF;&#x110000;&#1114111;&#128512;&#xZZ;", "&#12345678;", "&unknown; &a; &toolongname;",
  "&amp", "&&amp;;", "<a href=\"x>y\">link</a>", "<svg><path/></svg>after", "<iframe src=x></iframe>z", "<object>o</object>p", "<template>t</template>u",
  "<noscript>n</noscript>v", "x <3 y > z", "1 < 2", "<p\n>multi\nline</p\n>", "caf\u00e9 \u65e5\u672c\u8a9e \ud83d\ude00", "\ufeff<p>bom</p>", "a\u0085b",
  "a\ufeffb", " \ufeff trimmed \ufeff ", "a\u2028b\u2029c", "<p>a</p>\r\n<p>b</p>", "line1\r\nline2", "<h1>t</h1><h2>u</h2>text",
  "<p>one</p>   <p>two</p>", "<body>\n\n\n  <p>x</p>\n\n\n\n<p>y</p></body>", "<title>  spaced \n title </title>", "<title></title>x", "<title>&#xD800;</title>",
  "<scripty>keep</scripty>", "<headline>h</headline>", "<p>a<!--x-->b</p>", "<p>a</p><!--x", "<style>x</style", "</script>stray", "<br",
];
const htmlCases = htmls.map((html) => ({ html, out: htmlToText(html) }));

// ---- kgw_url_fetch: safeFetchText, scripted ----
const b64 = (s: string | number[]): string => Buffer.from(typeof s === "string" ? s : Uint8Array.from(s)).toString("base64");
type Scripted = { status?: number; headers?: Record<string, string>; chunks?: string[]; throw?: string };
const ok = (body: string, type = "text/html; charset=utf-8", extra: Record<string, string> = {}): Scripted => ({ headers: { "content-type": type, ...extra }, chunks: [b64(body)] });
const redirect = (status: number, location?: string): Scripted => ({ status, headers: location === undefined ? {} : { location }, chunks: [] });
const D: Record<string, string[]> = {
  "example.com": ["93.184.216.34"], "other.example": ["93.184.216.35"], "internal.example": ["10.0.0.5"], "six.example": ["2606:4700:4700::1111"],
  "mixed.example": ["93.184.216.34", "10.0.0.1"], "empty.example": [], "xn--bcher-kva.example": ["93.184.216.36"],
};
interface Scenario { name: string; url: string; options?: { maxBytes?: number }; dns?: Record<string, string[]>; responses: Scripted[] }
const scenarios: Scenario[] = [
  { name: "html_page", url: "https://example.com/page?q=1", responses: [ok("<title>Tides</title><p>Low tide</p>")] },
  { name: "html_no_title_root", url: "https://example.com/", responses: [ok("<p>x</p>")] },
  { name: "html_no_title_path", url: "http://example.com/a/b.html", responses: [ok("<p>x</p>")] },
  { name: "plain_text", url: "https://example.com/n.txt", responses: [ok("  a\r\nb\rc  ", "text/plain")] },
  { name: "markdown", url: "https://example.com/r.md", responses: [ok("# T\n\nbody\n", "text/markdown")] },
  { name: "json", url: "https://example.com/d.json", responses: [ok("{\"a\": 1}", "application/json; charset=utf-8")] },
  { name: "upper_media_type", url: "https://example.com/", responses: [ok("<p>x</p>", "TEXT/HTML")] },
  { name: "empty_body", url: "https://example.com/", responses: [{ headers: { "content-type": "text/plain" }, chunks: [] }] },
  { name: "multi_chunk", url: "https://example.com/", responses: [{ headers: { "content-type": "text/plain" }, chunks: [b64("ab"), b64("cd"), b64("ef")] }] },
  { name: "latin1_charset", url: "https://example.com/", responses: [{ headers: { "content-type": "text/plain; charset=iso-8859-1" }, chunks: [b64([0x63, 0x61, 0x66, 0xe9])] }] },
  { name: "quoted_charset", url: "https://example.com/", responses: [{ headers: { "content-type": "text/plain; charset=\"utf-8\"" }, chunks: [b64("caf\u00e9")] }] },
  { name: "unknown_charset_falls_back", url: "https://example.com/", responses: [{ headers: { "content-type": "text/plain; charset=bogus-xyz" }, chunks: [b64("caf\u00e9")] }] },
  { name: "utf8_bom", url: "https://example.com/", responses: [{ headers: { "content-type": "text/plain" }, chunks: [b64([0xef, 0xbb, 0xbf, 0x68, 0x69])] }] },
  { name: "invalid_utf8", url: "https://example.com/", responses: [{ headers: { "content-type": "text/plain" }, chunks: [b64([0x61, 0xff, 0x62, 0xc3])] }] },
  { name: "utf8_split_across_chunks", url: "https://example.com/", responses: [{ headers: { "content-type": "text/plain" }, chunks: [b64([0xc3]), b64([0xa9])] }] },
  { name: "ftp_scheme", url: "ftp://example.com/", responses: [] },
  { name: "not_a_url", url: "not a url", responses: [] },
  { name: "empty_url", url: "", responses: [] },
  { name: "credentials", url: "https://user:pw@example.com/", responses: [] },
  { name: "user_only", url: "https://user@example.com/", responses: [] },
  { name: "bad_port_8080", url: "http://example.com:8080/", responses: [] },
  { name: "port_443_on_http", url: "http://example.com:443/b", responses: [ok("<p>x</p>")] },
  { name: "port_80_on_https", url: "https://example.com:80/", responses: [ok("<p>x</p>")] },
  { name: "unresolved_host", url: "https://nothing.example/", responses: [] },
  { name: "empty_address_list", url: "https://empty.example/", responses: [] },
  { name: "mixed_addresses", url: "https://mixed.example/", responses: [] },
  { name: "internal_host", url: "https://internal.example/", responses: [] },
  { name: "v6_host", url: "http://six.example/x", responses: [ok("<p>v6</p>")] },
  { name: "literal_loopback", url: "http://127.0.0.1/", responses: [] },
  { name: "literal_decimal", url: "http://2130706433/", responses: [] },
  { name: "literal_hex", url: "http://0x7f.1/", responses: [] },
  { name: "literal_v6_loopback", url: "http://[::1]/", responses: [] },
  { name: "literal_v6_mapped", url: "http://[::ffff:7f00:1]/", responses: [] },
  { name: "literal_public_v4", url: "https://93.184.216.34/x", responses: [ok("<p>lit</p>")] },
  { name: "literal_public_v6", url: "http://[2606:4700:4700::1111]/x", responses: [ok("<p>lit6</p>")] },
  { name: "literal_metadata", url: "http://169.254.169.254/latest/meta-data/", responses: [] },
  { name: "uppercase_host_and_scheme", url: "HTTPS://EXAMPLE.COM/Path", responses: [ok("<p>x</p>")] },
  { name: "trailing_dot_host", url: "https://example.com./", responses: [ok("<p>x</p>")] },
  { name: "idn_host", url: "https://b\u00fccher.example/", responses: [ok("<p>x</p>")] },
  { name: "fragment_and_query", url: "https://example.com/a?b=c#frag", responses: [ok("<p>x</p>")] },
  { name: "redirect_relative_chain", url: "https://example.com/first", responses: [redirect(301, "/second"), redirect(302, "https://other.example/third"), redirect(308, "fourth"), ok("<p>done</p>")] },
  { name: "redirect_to_internal", url: "https://example.com/", responses: [redirect(302, "http://internal.example/admin")] },
  { name: "redirect_to_file", url: "https://example.com/", responses: [redirect(301, "file:///etc/passwd")] },
  { name: "redirect_to_literal", url: "https://example.com/", responses: [redirect(307, "http://127.0.0.1:80/")] },
  { name: "redirect_loop_limit", url: "https://example.com/", responses: [redirect(302, "/loop")] },
  { name: "redirect_three_then_ok", url: "https://example.com/", responses: [redirect(302, "/a"), redirect(302, "/b"), redirect(302, "/c"), ok("<p>fin</p>")] },
  { name: "redirect_no_location", url: "https://example.com/", responses: [redirect(303)] },
  { name: "redirect_invalid_location", url: "https://example.com/", responses: [redirect(302, "http://")] },
  { name: "redirect_protocol_relative", url: "https://example.com/", responses: [redirect(302, "//other.example/x"), ok("<p>x</p>")] },
  { name: "redirect_query_only", url: "https://example.com/a?x=1", responses: [redirect(302, "?y=2"), ok("<p>x</p>")] },
  { name: "status_300_not_followed", url: "https://example.com/", responses: [{ status: 300, headers: { "content-type": "text/html", location: "/x" }, chunks: [b64("x")] }] },
  { name: "status_404", url: "https://example.com/", responses: [{ status: 404, headers: { "content-type": "text/html" }, chunks: [b64("missing")] }] },
  { name: "status_500", url: "https://example.com/", responses: [{ status: 500, headers: { "content-type": "text/html" }, chunks: [] }] },
  { name: "status_201_ok", url: "https://example.com/", responses: [{ status: 201, headers: { "content-type": "text/plain" }, chunks: [b64("made")] }] },
  { name: "image_type", url: "https://example.com/", responses: [ok("x", "image/png")] },
  { name: "missing_type", url: "https://example.com/", responses: [{ headers: {}, chunks: [b64("x")] }] },
  { name: "empty_type_params_only", url: "https://example.com/", responses: [ok("x", "; charset=utf-8")] },
  { name: "declared_over_cap", url: "https://example.com/", options: { maxBytes: 100 }, responses: [ok("x".repeat(500), "text/html", { "content-length": "500" })] },
  { name: "declared_at_cap", url: "https://example.com/", options: { maxBytes: 100 }, responses: [ok("x".repeat(100), "text/plain", { "content-length": "100" })] },
  { name: "streamed_over_cap", url: "https://example.com/", options: { maxBytes: 100 }, responses: [{ headers: { "content-type": "text/plain" }, chunks: Array.from({ length: 10 }, () => b64("x".repeat(40))) }] },
  { name: "streamed_at_cap", url: "https://example.com/", options: { maxBytes: 100 }, responses: [{ headers: { "content-type": "text/plain" }, chunks: [b64("x".repeat(60)), b64("y".repeat(40))] }] },
  { name: "cap_kb_message", url: "https://example.com/", options: { maxBytes: 5000 }, responses: [ok("x".repeat(6000), "text/plain", { "content-length": "6000" })] },
  { name: "cap_mb_message", url: "https://example.com/", options: { maxBytes: 3 * 1024 * 1024 }, responses: [ok("x", "text/plain", { "content-length": String(4 * 1024 * 1024) })] },
  { name: "content_length_garbage", url: "https://example.com/", options: { maxBytes: 100 }, responses: [ok("x", "text/plain", { "content-length": "abc" })] },
  { name: "content_length_empty", url: "https://example.com/", options: { maxBytes: 100 }, responses: [ok("x", "text/plain", { "content-length": "" })] },
  { name: "transport_throws", url: "https://example.com/", responses: [{ throw: "connect ECONNREFUSED\nmore   lines" }] },
  { name: "transport_throws_long", url: "https://example.com/", responses: [{ throw: "e".repeat(300) }] },
  { name: "transport_throws_unicode", url: "https://example.com/", responses: [{ throw: "caf\u00e9 \u65e5\u672c " + "z".repeat(170) }] },
  { name: "throw_on_second_hop", url: "https://example.com/", responses: [redirect(302, "/x"), { throw: "boom" }] },
];
const mapBody = (chunks: string[]): ReadableStream<Uint8Array> | null =>
  chunks.length === 0 ? null : new ReadableStream<Uint8Array>({ start(c) { for (const ch of chunks) c.enqueue(new Uint8Array(Buffer.from(ch, "base64"))); c.close(); } });
const fetchCases = [];
for (const s of scenarios) {
  const calls: { url: string; host: string }[] = [];
  const dnsMap = s.dns ?? D;
  const f = (async (input: string | URL | Request, init?: RequestInit) => {
    const headers = (init?.headers ?? {}) as Record<string, string>;
    calls.push({ url: new URL(String(input)).toString(), host: headers.host ?? "" });
    const r = s.responses[Math.min(calls.length - 1, s.responses.length - 1)]!;
    if (r.throw !== undefined) throw new Error(r.throw);
    return new Response(mapBody(r.chunks ?? []), { status: r.status ?? 200, headers: r.headers ?? {} });
  }) as unknown as typeof fetch;
  const result = await safeFetchText(s.url, { fetch: f, resolve: async (h) => dnsMap[h] ?? [], ...(s.options?.maxBytes !== undefined ? { maxBytes: s.options.maxBytes } : {}) });
  fetchCases.push({ ...s, dns: dnsMap, result, calls });
}

const kgw = kgwCases();
const publish = await skillPublishCases();

const json = JSON.stringify({ guides, ports, mcp, blocked, html: htmlCases, fetch: fetchCases, kgw, publish }, null, 1)
  .replace(/[\u007f-\uffff]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);
writeFileSync(new URL("../tests/fixtures/differential.json", import.meta.url), json + "\n");
console.log(`guides ${guides.cases.length}, ports ${ports.cases.length}, mcp ${mcp.length}, blocked ${blocked.length}, html ${htmlCases.length}, fetch ${fetchCases.length}, kgw ${kgw.sniff.length + kgw.index.length + kgw.names.length}, publish ${publish.length}`);
