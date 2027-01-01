// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-FLEET.L21 (ADR-0846): with a token attached git follows no redirect. A repo renamed on the same host is
// asked for its final address and cloned there; a repo sent to another host fails naming that host, and the
// other host never sees the token. The general token goes only to the public hosts by their exact name.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cloneCommand, cloneWithToken, followSameOrigin, generalTokenHost, hostTokenForUrl, typedCloneToken } from "./workspace.ts";

describe("the address origin", () => {
  test("drops the default port, so example.com:443 is the same host as example.com", () => {
    expect(cloneCommand("https://example.com:443/acme/widget.git", "/dst", "tok1", {}).env.GIT_CONFIG_KEY_0).toBe("http.https://example.com/.extraHeader");
    expect(typedCloneToken("https://example.com:443/acme/widget.git", "tok1", "example.com").token).toBe("tok1");
  });
});

describe("the general token", () => {
  test("goes to the public hosts by exact name only", () => {
    expect(generalTokenHost("https://github.com/acme/widget")).toBe(true);
    expect(generalTokenHost("https://gitlab.com/acme/widget")).toBe(true);
    expect(generalTokenHost("https://dev.azure.com/acme/p/_git/widget")).toBe(true);
    expect(generalTokenHost("https://github.example.com/acme/widget")).toBe(false);
    expect(generalTokenHost("https://gitlab.corp.example/acme/widget")).toBe(false);
    expect(generalTokenHost("https://github.com:8443/acme/widget")).toBe(false);
  });
  test("is not picked for a host that only contains github", () => {
    expect(hostTokenForUrl("https://github.example.com/acme/widget", { LUCID_GIT_PAT: "general" })).toBeNull();
    expect(hostTokenForUrl("https://github.com/acme/widget", { LUCID_GIT_PAT: "general" })).toBe("general");
  });
});

const tools = !!Bun.which("git") && !!Bun.which("openssl");

describe("a clone with a token on a server that redirects", () => {
  let root = "";
  const seen: { server: "first" | "second"; path: string; auth: string | null; agent?: string }[] = [];
  let first: ReturnType<typeof Bun.serve> | null = null;
  let second: ReturnType<typeof Bun.serve> | null = null;
  const keys = ["HOME", "GIT_CONFIG_NOSYSTEM", "GIT_CONFIG_GLOBAL", "GIT_SSL_NO_VERIFY", "NODE_TLS_REJECT_UNAUTHORIZED"] as const;
  const saved: Record<string, string | undefined> = {};

  const backend = async (req: Request, path: string): Promise<Response> => {
    const env: Record<string, string> = {
      PATH: process.env.PATH ?? "", GIT_PROJECT_ROOT: join(root, "srv"), GIT_HTTP_EXPORT_ALL: "1", PATH_INFO: path,
      QUERY_STRING: new URL(req.url).search.slice(1), REQUEST_METHOD: req.method, CONTENT_TYPE: req.headers.get("content-type") ?? "",
      GIT_PROTOCOL: req.headers.get("git-protocol") ?? "", GIT_CONFIG_NOSYSTEM: "1", HOME: root,
    };
    if (req.headers.get("content-encoding")) env.HTTP_CONTENT_ENCODING = req.headers.get("content-encoding")!;
    const body = req.method === "POST" ? new Uint8Array(await req.arrayBuffer()) : undefined;
    const p = Bun.spawn(["git", "http-backend"], { env, stdin: body ?? "ignore", stdout: "pipe", stderr: "ignore" });
    const out = new Uint8Array(await new Response(p.stdout).arrayBuffer());
    await p.exited;
    let i = 0;
    while (i + 3 < out.length && !(out[i] === 13 && out[i + 1] === 10 && out[i + 2] === 13 && out[i + 3] === 10)) i++;
    const headers = new Headers();
    let status = 200;
    for (const line of new TextDecoder().decode(out.slice(0, i)).split("\r\n")) {
      const at = line.indexOf(":");
      if (at < 0) continue;
      const k = line.slice(0, at).trim();
      if (k.toLowerCase() === "status") status = parseInt(line.slice(at + 1), 10);
      else headers.set(k, line.slice(at + 1).trim());
    }
    return new Response(out.slice(i + 4), { status, headers });
  };

  beforeAll(async () => {
    if (!tools) return;
    root = mkdtempSync(join(tmpdir(), "clone-moved-"));
    for (const k of keys) saved[k] = process.env[k];
    Object.assign(process.env, { HOME: root, GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: join(root, "gitconfig"), GIT_SSL_NO_VERIFY: "1", NODE_TLS_REJECT_UNAUTHORIZED: "0" });
    writeFileSync(join(root, "gitconfig"), "");
    const run = async (cmd: string[], cwd = root): Promise<void> => {
      const p = Bun.spawn(cmd, { cwd, stdout: "ignore", stderr: "pipe" });
      if ((await p.exited) !== 0) throw new Error(`${cmd.join(" ")}: ${await new Response(p.stderr).text()}`);
    };
    await run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "key.pem", "-out", "cert.pem", "-days", "1", "-subj", "/CN=localhost"]);
    await run(["git", "init", "-q", "--bare", "-b", "main", join(root, "srv", "widget.git")]);
    await run(["git", "init", "-q", "-b", "main", join(root, "work")]);
    await run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "one"], join(root, "work"));
    await run(["git", "push", "-q", join(root, "srv", "widget.git"), "main"], join(root, "work"));
    const tls = { cert: Bun.file(join(root, "cert.pem")), key: Bun.file(join(root, "key.pem")) };
    second = Bun.serve({
      port: 0, hostname: "127.0.0.1", tls,
      fetch(req) {
        const u = new URL(req.url);
        seen.push({ server: "second", path: u.pathname, auth: req.headers.get("authorization") });
        return backend(req, u.pathname);
      },
    });
    const secondPort = second.port;
    first = Bun.serve({
      port: 0, hostname: "127.0.0.1", tls,
      fetch(req) {
        const u = new URL(req.url);
        seen.push({ server: "first", path: u.pathname, auth: req.headers.get("authorization"), agent: req.headers.get("user-agent") ?? "" });
        // /old.git was renamed to /widget.git on this host; /away.git moved to another host; /widget answers
        // with its .git form, as gitlab.com does.
        if (u.pathname.startsWith("/mirror/")) return Response.redirect(`https://localhost:${secondPort}${u.pathname.replace("/mirror/", "/")}${u.search}`, 302);
        if (u.pathname.startsWith("/widget/")) return Response.redirect(`https://127.0.0.1:${first!.port}${u.pathname.replace("/widget/", "/widget.git/")}${u.search}`, 301);
        if (u.pathname.startsWith("/old.git/")) return Response.redirect(`https://127.0.0.1:${first!.port}${u.pathname.replace("/old.git/", "/widget.git/")}${u.search}`, 301);
        if (u.pathname.startsWith("/away.git/")) return Response.redirect(`https://localhost:${secondPort}${u.pathname.replace("/away.git/", "/widget.git/")}${u.search}`, 302);
        return backend(req, u.pathname);
      },
    });
  });

  afterAll(() => {
    first?.stop(true);
    second?.stop(true);
    for (const k of keys) { if (saved[k] === undefined) delete process.env[k]; else process.env[k] = saved[k]; }
    if (root) rmSync(root, { recursive: true, force: true });
  });

  test.skipIf(!tools)("renamed on the same host: clones the final address", async () => {
    const r = await cloneWithToken(`https://127.0.0.1:${first!.port}/old.git`, "tok1", join(root, "a"));
    expect(r.error).toBeUndefined();
    expect(r.ok).toBe(true);
    expect(existsSync(join(r.path!, ".git"))).toBe(true);
    // The address asked for is recorded, so asking for it again finds this clone.
    expect(readFileSync(join(r.path!, ".git", "config"), "utf8")).toContain(`clonedFrom = https://127.0.0.1:${first!.port}/old.git\n`);
    expect(await cloneWithToken(`https://127.0.0.1:${first!.port}/old.git`, "tok1", join(root, "a"))).toEqual(r);
  }, 30_000);

  test.skipIf(!tools)("a login from the address is sent as given, on the move too", async () => {
    const from = seen.length;
    const r = await cloneWithToken(`https://deploy-1:made-up@127.0.0.1:${first!.port}/old.git`, undefined, join(root, "f"));
    expect(r.error).toBeUndefined();
    const sent = new Set(seen.slice(from).map((s) => s.auth));
    expect([...sent]).toEqual([`Basic ${Buffer.from("deploy-1:made-up").toString("base64")}`]);
  }, 30_000);

  test.skipIf(!tools)("an address without .git is tried again by git with .git, before any other request", async () => {
    const from = seen.length;
    const r = await cloneWithToken(`https://127.0.0.1:${first!.port}/widget`, "tok1", join(root, "c"));
    expect(r.error).toBeUndefined();
    expect(r.ok).toBe(true);
    expect(seen.slice(from).filter((s) => s.server === "first" && !(s.agent ?? "").startsWith("git/"))).toEqual([]);
  }, 30_000);

  test.skipIf(!tools)("a redirect setting for this address in the user's git config does not send the token on", async () => {
    const cfg = process.env.GIT_CONFIG_GLOBAL!;
    writeFileSync(cfg, `[http "https://127.0.0.1:${first!.port}/away.git"]\n\tfollowRedirects = true\n[http "https://127.0.0.1:${first!.port}"]\n\tfollowRedirects = true\n`);
    try {
      const r = await cloneWithToken(`https://127.0.0.1:${first!.port}/away.git`, "tok1", join(root, "d"));
      expect(r.ok).toBe(false);
      expect(seen.filter((s) => s.server === "second" && s.auth !== null)).toEqual([]);
    } finally { writeFileSync(cfg, ""); }
  }, 30_000);

  test.skipIf(!tools)("a same-host rewrite in the user's git config does not send the token on", async () => {
    const cfg = process.env.GIT_CONFIG_GLOBAL!;
    writeFileSync(cfg, `[url "https://127.0.0.1:${first!.port}/mirror/"]\n\tinsteadOf = https://127.0.0.1:${first!.port}/\n`);
    try {
      const r = await cloneWithToken(`https://127.0.0.1:${first!.port}/widget.git`, "tok1", join(root, "e"));
      expect(r.ok).toBe(false);
      expect(seen.filter((s) => s.server === "second" && s.auth !== null)).toEqual([]);
    } finally { writeFileSync(cfg, ""); }
  }, 30_000);

  test.skipIf(!tools)("moved to another host: fails naming it, and that host never sees the token", async () => {
    const r = await cloneWithToken(`https://127.0.0.1:${first!.port}/away.git`, "tok1", join(root, "b"));
    expect(r.ok).toBe(false);
    expect(r.error ?? "").toContain("localhost");
    expect(seen.filter((s) => s.server === "second" && s.auth !== null)).toEqual([]);
  }, 30_000);
});

describe("asking a redirected address for its final place", () => {
  const TOKEN = "Tok1abc";
  let srv: ReturnType<typeof Bun.serve> | null = null;
  const loc: Record<string, string> = {};
  beforeAll(() => {
    srv = Bun.serve({
      port: 0, hostname: "127.0.0.1",
      fetch(req) {
        const to = loc[new URL(req.url).pathname];
        return to ? new Response(null, { status: 301, headers: { location: to } }) : new Response("nope", { status: 404 });
      },
    });
    const enc = encodeURIComponent(TOKEN);
    Object.assign(loc, {
      "/bad.git/info/refs": "https://[",
      "/away.git/info/refs": `http://${TOKEN.toLowerCase()}.example.org/widget.git/info/refs`,
      "/file.git/info/refs": "file:///tmp/widget.git/info/refs",
      "/plain.git/info/refs": "http://example.org/widget.git/info/refs",
      "/leak.git/info/refs": `/x-${enc}/widget.git/info/refs`,
    });
  });
  afterAll(() => { srv?.stop(true); });
  const base = (): string => `http://127.0.0.1:${srv!.port}`;

  test("a Location that does not parse is an error, not a throw", async () => {
    const r = await followSameOrigin(`${base()}/bad.git`, TOKEN);
    expect(r.url).toBeUndefined();
    expect(r.error ?? "").not.toBe("");
  });
  test("another host is named only when the name holds no form of the token", async () => {
    const r = await followSameOrigin(`${base()}/away.git`, TOKEN);
    expect(r.url).toBeUndefined();
    expect((r.error ?? "").toLowerCase()).not.toContain(TOKEN.toLowerCase());
    const p = await followSameOrigin(`${base()}/plain.git`, TOKEN);
    expect(p.error ?? "").toContain("http://example.org");
  });
  test("a file: address is named as such", async () => {
    const r = await followSameOrigin(`${base()}/file.git`, TOKEN);
    expect(r.error ?? "").toContain("file:");
  });
  test("a final address holding the token is refused", async () => {
    const r = await followSameOrigin(`${base()}/leak.git`, TOKEN);
    expect(r.url).toBeUndefined();
    expect(r.error ?? "").not.toContain(encodeURIComponent(TOKEN));
  });
});
