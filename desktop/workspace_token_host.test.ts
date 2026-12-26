// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-FLEET.L21 (ADR-0846): the engine uses a typed clone token only for the host it was typed for (`patHost`,
// host and port, lower case). Another host is refused before anything runs; a request that does not name the
// host does not use the typed token and says why. The auth header git sends is scoped to the address's host
// and never reaches a server the clone is redirected to.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as ws from "./workspace.ts";

type Typed = { token: string | null; refuse?: string; note?: string };
// Read through the namespace so a missing export fails as an assertion, not a load error.
const typedCloneToken = (ws as unknown as { typedCloneToken?: (url: string, pat?: string, patHost?: string) => Typed }).typedCloneToken;
const typedFn = (): NonNullable<typeof typedCloneToken> => {
  expect(typeof typedCloneToken).toBe("function");
  return typedCloneToken!;
};
type CloneRepo4 = (url: string, tokenOverride?: string, parentDir?: string, patHost?: string) => ReturnType<typeof ws.cloneRepo>;

describe("typedCloneToken", () => {
  test("uses the typed token on the host it was typed for", () => {
    expect(typedFn()("https://example.com/acme/widget.git", "tok1", "example.com").token).toBe("tok1");
    expect(typedFn()("https://EXAMPLE.com/acme/widget.git", "tok1", "Example.COM").token).toBe("tok1");
    expect(typedFn()("https://example.com:8443/acme/widget.git", "tok1", "example.com:8443").token).toBe("tok1");
  });
  test("refuses it for another host and names both", () => {
    const r = typedFn()("https://example.org/acme/widget.git", "tok1", "example.com");
    expect(r.token).toBeNull();
    expect(r.refuse ?? "").toContain("example.com");
    expect(r.refuse ?? "").toContain("example.org");
  });
  test("refuses it for another port on the same name", () => {
    const r = typedFn()("https://example.com:8443/acme/widget.git", "tok1", "example.com");
    expect(r.token).toBeNull();
    expect(r.refuse ?? "").not.toBe("");
  });
  test("without the host it was typed for, does not use it and says why", () => {
    const r = typedFn()("https://example.com/acme/widget.git", "tok1", undefined);
    expect(r.token).toBeNull();
    expect(r.refuse).toBeUndefined();
    expect(r.note ?? "").not.toBe("");
  });
  test("never uses it for an ssh address", () => {
    expect(typedFn()("git@example.com:acme/widget.git", "tok1", "example.com").token).toBeNull();
  });
});

describe("cloneRepo with a token typed for another host", () => {
  let root = "";
  const saved = { sys: process.env.GIT_CONFIG_NOSYSTEM, global: process.env.GIT_CONFIG_GLOBAL };
  beforeAll(() => {
    root = mkdtempSync(join(tmpdir(), "clone-host-"));
    // If git does run, it reads no system or user config.
    process.env.GIT_CONFIG_NOSYSTEM = "1";
    process.env.GIT_CONFIG_GLOBAL = join(root, "gitconfig");
    writeFileSync(process.env.GIT_CONFIG_GLOBAL, "");
  });
  afterAll(() => {
    if (saved.sys === undefined) delete process.env.GIT_CONFIG_NOSYSTEM; else process.env.GIT_CONFIG_NOSYSTEM = saved.sys;
    if (saved.global === undefined) delete process.env.GIT_CONFIG_GLOBAL; else process.env.GIT_CONFIG_GLOBAL = saved.global;
    rmSync(root, { recursive: true, force: true });
  });
  test("is refused before anything runs", async () => {
    const parent = join(root, "parent");
    // Port 9 on loopback: nothing listens, so no request leaves this machine whatever happens.
    const r = await (ws.cloneRepo as CloneRepo4)("https://127.0.0.1:9/acme/widget.git", "tok1", parent, "example.com");
    expect(r.ok).toBe(false);
    expect(r.error ?? "").toContain("example.com");
    expect(existsSync(parent)).toBe(false);
  });
});

describe("cloneCommand", () => {
  test("scopes the auth header to the host of the address", () => {
    const c = ws.cloneCommand("https://example.com/acme/widget.git", "/dst", "tok1", {});
    expect(c.env.GIT_CONFIG_KEY_0).toBe("http.https://example.com/.extraHeader");
    expect(c.env.GIT_CONFIG_VALUE_0!.startsWith("Authorization: Basic ")).toBe(true);
    const ported = ws.cloneCommand("https://example.com:8443/acme/widget.git", "/dst", "tok1", {});
    expect(ported.env.GIT_CONFIG_KEY_0).toBe("http.https://example.com:8443/.extraHeader");
  });
});

const tools = !!Bun.which("git") && !!Bun.which("openssl");

describe("a clone redirected to another host", () => {
  let root = "";
  const seen: { server: "first" | "second"; method: string; path: string; auth: string | null }[] = [];
  let first: ReturnType<typeof Bun.serve> | null = null;
  let second: ReturnType<typeof Bun.serve> | null = null;
  let gitEnv: Record<string, string> = {};

  beforeAll(async () => {
    if (!tools) return;
    root = mkdtempSync(join(tmpdir(), "clone-redirect-"));
    gitEnv = { PATH: process.env.PATH ?? "", HOME: root, GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: join(root, "gitconfig"), GIT_TERMINAL_PROMPT: "0" };
    writeFileSync(join(root, "gitconfig"), "");
    const run = async (cmd: string[], cwd = root): Promise<void> => {
      const p = Bun.spawn(cmd, { cwd, env: gitEnv, stdout: "ignore", stderr: "pipe" });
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
      async fetch(req) {
        const u = new URL(req.url);
        seen.push({ server: "second", method: req.method, path: u.pathname, auth: req.headers.get("authorization") });
        const env: Record<string, string> = {
          ...gitEnv, GIT_PROJECT_ROOT: join(root, "srv"), GIT_HTTP_EXPORT_ALL: "1", PATH_INFO: u.pathname,
          QUERY_STRING: u.search.slice(1), REQUEST_METHOD: req.method, CONTENT_TYPE: req.headers.get("content-type") ?? "",
          GIT_PROTOCOL: req.headers.get("git-protocol") ?? "",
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
          const v = line.slice(at + 1).trim();
          if (k.toLowerCase() === "status") status = parseInt(v, 10);
          else headers.set(k, v);
        }
        return new Response(out.slice(i + 4), { status, headers });
      },
    });
    const secondPort = second.port;
    first = Bun.serve({
      port: 0, hostname: "127.0.0.1", tls,
      fetch(req) {
        const u = new URL(req.url);
        seen.push({ server: "first", method: req.method, path: u.pathname, auth: req.headers.get("authorization") });
        return Response.redirect(`https://localhost:${secondPort}${u.pathname}${u.search}`, 302);
      },
    });
  });

  afterAll(() => {
    first?.stop(true);
    second?.stop(true);
    if (root) rmSync(root, { recursive: true, force: true });
  });

  test.skipIf(!tools)("never sends the token to the server it was redirected to", async () => {
    const url = `https://127.0.0.1:${first!.port}/widget.git`;
    const dest = join(root, "dest");
    const c = ws.cloneCommand(url, dest, "tok1", {});
    const p = Bun.spawn(["git", "-c", "http.sslVerify=false", ...c.argv], { env: { ...gitEnv, ...c.env }, stdout: "ignore", stderr: "ignore" });
    await p.exited;
    expect(seen.some((s) => s.server === "first" && s.auth !== null)).toBe(true);
    expect(seen.filter((s) => s.server === "second" && s.auth !== null)).toEqual([]);
  }, 30_000);
});
