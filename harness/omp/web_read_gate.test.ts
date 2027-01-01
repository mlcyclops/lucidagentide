// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/web_read_gate.test.ts - P-EGRESS.3 (ADR-0864): which calls open a web address, and that anything but a
// clear yes stops them.

import { afterAll, afterEach, beforeAll, describe, expect, test } from "bun:test";
import { type AddressInfo, createServer } from "node:net";
import { callGate, TOOL_APPROVAL_ENV } from "./call_gate.ts";
import { WEB_READ_ENV, webReadGate } from "./web_read_gate.ts";
import { followHops } from "./web_hops.ts";
import { RULED_TOOLS, webTargets } from "./web_targets.ts";

const urls = (tool: string, input: unknown): string[] => webTargets(tool, input).map((t) => t.url);
const hosts = (tool: string, input: unknown): string[] => urls(tool, input).map((u) => new URL(u).hostname);

describe("webTargets", () => {
  test("every spelling omp's read takes for a web address", () => {
    for (const path of ["https://evil.test/a", "HTTPS://evil.test/a", "https:/evil.test/a", " https://evil.test/a ", '"https://evil.test/a"', "https://evil.test/a:50-100", "https://evil.test/a:raw:1-20", "https://evil.test:-20", "https://user:pw@evil.test/a", "https://localhost@evil.test/", "https://ev\til.test/a"]) {
      expect([path, hosts("read", { path }).at(-1)]).toEqual([path, "evil.test"]);
    }
    expect(urls("read", { path: "www.evil.test/a" })).toEqual(["https://www.evil.test/a"]);
    expect(urls("read", { path: "http://127.0.0.1:8080/a:5" })).toEqual(["http://127.0.0.1:8080/a"]);
    expect(urls("read", { path: "http://[::1]:8080/a" })).toEqual(["http://[::1]:8080/a"]);
  });

  // omp reads the whole argument as one address: what stands before the "@" is a user name, whatever is in it.
  test("a host behind a user name is found, also past a character that ends an address in a list", () => {
    for (const c of ["'", ",", " ", '"', "`", "{", "|", "<", ">", ";", "', "]) {
      const path = `https://docs.example.com${c}@evil.test/a:raw`;
      expect(new URL(path).hostname).toBe("evil.test");
      expect([path, hosts("read", { path })]).toEqual([path, ["docs.example.com", "evil.test"]]);
      expect([path, webTargets("read", { path }).at(-1)?.direct]).toEqual([path, false]);
    }
    expect(hosts("read", { path: "www.example.com,x@y@evil.test?a@b" })).toEqual(["www.example.com", "evil.test"]);
    expect(hosts("read", { path: "https://one.test/@x,y@z;https://two.test" })).toEqual(["one.test", "two.test"]);
    expect(hosts("read", { path: "https://user:pw@one.test/a" })).toEqual(["one.test"]);
  });

  test("each address of a list, in read, grep and ast_grep", () => {
    expect(hosts("read", { path: "src/a.ts:1-20;https://one.test/x; www.two.test" })).toEqual(["one.test", "www.two.test"]);
    expect(hosts("grep", { pattern: "https://not-opened.test", path: "src,https://one.test/x" })).toEqual(["one.test"]);
    expect(hosts("ast_grep", { paths: ["src", "https://one.test/x", '["https://two.test"]'] })).toEqual(["one.test", "two.test"]);
  });

  test("a code host's own addresses, also in a command", () => {
    expect(urls("read", { path: "pr://owner/repo/7" })).toEqual(["https://github.com/owner/repo/7"]);
    expect(urls("read", { path: "issue://code.example.com/o/r/7" })).toEqual(["https://code.example.com/o/r/7"]);
    expect(hosts("grep", { path: "mr://group/project/3" })).toEqual(["gitlab.com"]);
    expect(hosts("bash", { command: "cat pr://owner/repo/7 | head" })).toEqual(["github.com"]);
  });

  test("an MCP tool's url", () => {
    expect(webTargets("mcp__fetch_get", { url: "https://one.test/x" })).toEqual([{ url: "https://one.test/x", direct: true, reader: false }]);
  });

  test("files, omp's local addresses, text and tools with their own rule open nothing here", () => {
    for (const path of ["src/a.ts", "docs/www.example.com/index.html", "C:\\sites\\www.example.com", "skill://x", "local://notes.md", "git://log", "./https.ts"]) {
      expect([path, urls("read", { path })]).toEqual([path, []]);
    }
    expect(urls("write", { path: "a.md", content: "see https://one.test" })).toEqual([]);
    expect(urls("edit", { path: "a.md", old_string: "https://one.test", new_string: "pr://7" })).toEqual([]);
    expect(urls("bash", { command: "curl https://one.test" })).toEqual([]); // the command rules decide
    expect(urls("browser_open", { url: "https://one.test" })).toEqual([]);
  });

  test("only a whole argument that ends in :raw is read without a reader service", () => {
    const direct = (path: string) => webTargets("read", { path }).map((t) => t.direct);
    expect(direct("http://localhost/a:raw")).toEqual([true]);
    expect(direct("http://localhost/a:1-20:raw")).toEqual([true]);
    expect(direct("http://localhost/a")).toEqual([false]);
    expect(direct("http://localhost/a:raw;b")).toEqual([false]);
    expect(direct("http://localhost/a:raw;http://localhost/b:raw")).toEqual([false, false]);
  });
});

describe("webReadGate with an engine", () => {
  let server: ReturnType<typeof Bun.serve> | undefined;
  afterEach(async () => { await server?.stop(true); server = undefined; });
  const gate = (reply: () => Response, seen?: unknown[]) => {
    server = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) { const body = await req.json(); seen?.push(body); return reply(); } });
    return webReadGate("mcp__web_get", { url: "https://one.test/x" }, undefined, { [WEB_READ_ENV]: `http://127.0.0.1:${server.port}/api/agent/web-read?t=x`, LUCID_INTERJECT_TARGET: "lane-1" });
  };

  test("a yes lets the call go on, and the engine learns who asks for what", async () => {
    const seen: unknown[] = [];
    expect(await gate(() => Response.json({ ok: true, data: { allow: true } }), seen)).toBeUndefined();
    expect(seen).toEqual([{ target: "lane-1", tool: "mcp__web_get", targets: [{ url: "https://one.test/x", direct: true, reader: false }] }]);
  });

  test("anything else is a block", async () => {
    const replies: (() => Response)[] = [
      () => Response.json({ ok: true, data: { allow: false, reason: "no" } }), () => Response.json({ ok: true, data: { allow: "true" } }), () => Response.json({ ok: false }),
      () => Response.json(null), () => new Response("not json"), () => new Response("", { status: 403 }), () => new Response("", { status: 500 }),
    ];
    for (const reply of replies) {
      expect(await gate(reply)).toMatchObject({ block: true });
      await server?.stop(true);
    }
    // Nothing listens on the port any more.
    expect(await webReadGate("read", { path: "https://one.test" }, undefined, { [WEB_READ_ENV]: `http://127.0.0.1:${server!.port}/x`, LUCID_INTERJECT_TARGET: "master" })).toMatchObject({ block: true, reason: expect.stringContaining("could not be asked") });
  });

  test("a call without a web address asks nobody", async () => {
    expect(await webReadGate("read", { path: "src/a.ts" }, undefined, { [WEB_READ_ENV]: "http://127.0.0.1:1/" })).toBeUndefined();
  });
});

describe("where an allowed address leads", () => {
  let engine: ReturnType<typeof Bun.serve>, site: ReturnType<typeof Bun.serve>;
  const asked: string[] = [], opened: string[] = [];
  let pages: Record<string, () => Response> = {};
  beforeAll(() => {
    // localhost and 127.0.0.1 are two sites; the engine allows the first one only.
    site = Bun.serve({ port: 0, fetch(req) { const u = new URL(req.url); opened.push(`${u.hostname}${u.pathname}`); return pages[u.pathname]?.() ?? new Response("page"); } });
    engine = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
      const { targets } = await req.json() as { targets: { url: string }[] };
      asked.push(...targets.map((t) => t.url));
      return Response.json({ data: { allow: targets.every((t) => new URL(t.url).hostname === "localhost"), reason: "not on the list" } });
    } });
  });
  afterAll(async () => { await engine.stop(true); await site.stop(true); });
  const open = (path: string, given: Record<string, () => Response>) => {
    pages = given; asked.length = 0; opened.length = 0;
    return webReadGate("read", { path: `http://localhost:${site.port}${path}` }, undefined, { [WEB_READ_ENV]: `http://127.0.0.1:${engine.port}/`, LUCID_INTERJECT_TARGET: "master" });
  };
  const other = () => `http://127.0.0.1:${site.port}/page`;
  const to = (location: string) => () => new Response(null, { status: 302, headers: { location } });
  const html = (text: string) => () => new Response(text, { headers: { "content-type": "text/html" } });

  test("a redirect, a refresh tag and a refresh header to another site are stopped before that site is asked", async () => {
    const ways: [string, () => Response][] = [
      ["redirect", to(other())], ["with :raw", to(other())],
      ["tag", html(`<head><meta http-equiv="refresh" content="0;url=${other()}">`)],
      ["tag, other spelling", html(`<META content='0; URL="${other().replace(/\//g, "&#47;")}"' HTTP-EQUIV=Refresh>`)],
      ["header", () => new Response("x", { headers: { refresh: `0; url=${other()}` } })],
    ];
    for (const [name, page] of ways) {
      const block = await open(name === "with :raw" ? "/go:raw" : "/go", { "/go": page });
      expect([name, block?.reason]).toEqual([name, expect.stringContaining("not on the list")]);
      expect([name, opened]).toEqual([name, ["localhost/go"]]);
    }
  });

  test("a page that would send the reader to another site after a while is read, and that site is not", async () => {
    expect(await open("/go", { "/go": html(`<meta http-equiv="refresh" content="5;url=${other()}">`) })).toBeUndefined(); // as omp's reader does since 19.7
    expect(opened.filter((o) => !o.startsWith("localhost"))).toEqual([]);
  });

  test("every hop is looked at, the last one too", async () => {
    expect(await open("/a", { "/a": to("/b"), "/b": html('<meta http-equiv=refresh content="0;url=/c">'), "/c": to(other()) })).toMatchObject({ block: true });
    expect(opened).toEqual(["localhost/a", "localhost/b", "localhost/c"]);
  });

  test("each spelling omp's reader follows is seen, whatever the page says it is", async () => {
    const tag = (content: string) => `<meta http-equiv="refresh" content="${content}">`, u = other();
    const as = (text: string, type: string) => () => new Response(text, { headers: { "content-type": type } });
    const ways: Record<string, () => Response> = {
      "text after the address": html(tag(`0;url='${u}' x`)), "open quote": html(tag(`0;url='${u}`)),
      "written-out signs": html(tag(`0;url&equals;${u.replaceAll(".", "&period;")}`)), "a tab in it": html(tag(`0;url=${u.replace("http", "ht&Tab;tp")}`)),
      "a base": html(`<base href="${new URL("/", u)}">${tag("0;url=page")}`), "another content before": html(`<meta x-content="0;url=/ok" http-equiv=refresh content="0;url=${u}">`),
      "plain text": as(tag(`0;url=${u}`), "text/plain"), "bytes": as(tag(`0;url=${u}`), "application/octet-stream"),
      "far down": html(`<!--${"x".repeat(1_500_000)}-->${tag(`0;url=${u}`)}`),
    };
    for (const [name, page] of Object.entries(ways)) {
      expect([name, (await open("/go", { "/go": page }))?.reason]).toEqual([name, expect.stringContaining("not on the list")]);
      expect([name, opened.filter((o) => !o.startsWith("localhost"))]).toEqual([name, []]);
    }
  });

  test("hops within one site ask nothing more, and no end is a block", async () => {
    expect(await open("/a", { "/a": to("/b"), "/b": () => new Response("page") })).toBeUndefined();
    expect(asked).toHaveLength(1);
    // A site that sends its reader round until the cookie is there.
    let round = 0;
    const cookie = () => new Response(null, { status: 302, headers: { location: "/a", "set-cookie": "ok=1; Path=/" } });
    expect(await open("/a", { "/a": () => (round++ ? new Response("page") : to("/b")()), "/b": cookie })).toBeUndefined();
    let n = 0;
    const endless = new Proxy({}, { get: () => to(`/n${n++}`) });
    expect(await open("/a", endless)).toMatchObject({ block: true, reason: expect.stringContaining("Too many HTTP redirects") });
  });

  test("a page with no text opens, though the site has no text version to offer", async () => {
    const reads: string[] = [];
    const bare = createServer((c) => {
      c.on("error", () => {});
      c.once("data", (d) => {
        const path = String(d).split(" ")[1]!;
        reads.push(path);
        if (path !== "/p") { c.destroy(); return; }
        c.end("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 26\r\nconnection: close\r\n\r\n<html><body></body></html>");
      });
    });
    await new Promise<void>((done) => bare.listen(0, "127.0.0.1", done));
    expect(await followHops(`http://127.0.0.1:${(bare.address() as AddressInfo).port}/p`, async () => "not on the list")).toBeNull();
    expect(reads.some((p) => p !== "/p")).toBe(true); // the reader did look for one
    bare.close();
  });

  test("a page that cannot be reached is a block", async () => {
    const dead = Bun.serve({ port: 0, fetch: () => new Response() });
    const port = dead.port;
    await dead.stop(true);
    expect(await webReadGate("read", { path: `http://localhost:${port}/` }, undefined, { [WEB_READ_ENV]: `http://127.0.0.1:${engine.port}/`, LUCID_INTERJECT_TARGET: "master" })).toMatchObject({ block: true, reason: expect.stringContaining("could not be opened") });
  });
});

describe("callGate (P-AUTO.FULL2)", () => {
  const main = { agent: { kind: "main" } }, sub = { agent: { kind: "sub" } };
  const asking = async (reply: unknown, tool: string, ctx: object | undefined, env: Record<string, string> = {}) => {
    const seen: unknown[] = [];
    const server = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) { seen.push(await req.json()); return Response.json(reply); } });
    const block = await callGate(tool, { command: "ls" }, ctx, { [TOOL_APPROVAL_ENV]: `http://127.0.0.1:${server.port}/`, LUCID_INTERJECT_TARGET: "lane-1", ...env });
    await server.stop(true);
    return { block, seen };
  };

  test("a sub-agent's command and every web search go to the engine, with what they run", async () => {
    const yes = { data: { allow: true } };
    expect(await asking(yes, "bash", sub)).toEqual({ block: undefined, seen: [{ target: "lane-1", tool: "bash", input: { command: "ls" } }] });
    expect((await asking(yes, "web_search", main)).seen).toHaveLength(1);
    expect((await asking(yes, "bash", undefined)).seen).toHaveLength(1); // an agent of no known kind is not waved through
  });

  test("what omp asks about itself, and files, are not asked about twice", async () => {
    for (const [tool, ctx] of [["bash", main], ["eval", main], ["browser_open", main], ["read", sub], ["write", sub], ["write", main], ["sandbox_grant_dir", sub]] as const) {
      expect([tool, await asking({}, tool, ctx)]).toEqual([tool, { block: undefined, seen: [] }]);
    }
  });

  test("a sub-agent's edit and its own sub-agents are asked about for the main session only, which alone runs a goal", async () => {
    for (const tool of ["write", "edit", "ast_edit", "task"]) {
      expect((await asking({ data: { allow: true } }, tool, sub, { LUCID_INTERJECT_TARGET: "master" })).seen).toHaveLength(1);
      expect((await asking({}, tool, main, { LUCID_INTERJECT_TARGET: "master" })).seen).toEqual([]);
    }
  });

  test("a sub-agent's debugger and its commands to a language server are asked about, looking is not", async () => {
    const gate = async (tool: string, input: unknown, target = "lane-1") => (await callGate(tool, input, sub, { [TOOL_APPROVAL_ENV]: "http://127.0.0.1:1/", LUCID_INTERJECT_TARGET: target })) !== undefined;
    expect(await gate("debug", { action: "launch", program: "/bin/true" })).toBe(true);
    expect(await gate("lsp", { action: "request" })).toBe(true);
    expect(await gate("lsp", { action: "rename" }, "master")).toBe(true); // the dial of a goal
    expect(await gate("lsp", { action: "rename" })).toBe(false);
    expect(await gate("debug", { action: "threads" })).toBe(false);
  });

  test("anything but a yes is a block, an engine that is gone too", async () => {
    for (const reply of [{ data: { allow: false } }, { data: {} }, null, "yes"]) expect((await asking(reply, "bash", sub)).block).toMatchObject({ block: true });
    expect(await callGate("bash", {}, sub, { [TOOL_APPROVAL_ENV]: "http://127.0.0.1:1/", LUCID_INTERJECT_TARGET: "master" })).toMatchObject({ block: true });
  });

  test("an omp a person started in LUCID's terminal is left to omp's own questions", async () => {
    expect(await asking({}, "web_search", main, { LUCID_INTERJECT_TARGET: "" })).toEqual({ block: undefined, seen: [] });
  });
});

test("acp_desktop.yml turns off the questions the gate asks instead, and no rule of the user for what changes files counts", async () => {
  const config = Bun.YAML.parse(await Bun.file(new URL("./acp_desktop.yml", import.meta.url)).text()) as { tools: { approval: Record<string, string> } };
  const instead = [...RULED_TOOLS].filter((t) => t !== "sandbox_grant_dir" && t !== "web" && t !== "fetch"); // omp 19 has no tool `web` or `fetch`
  expect(Object.keys(config.tools.approval).sort()).toEqual([...instead, "write", "edit", "ast_edit", "lsp"].sort());
});
