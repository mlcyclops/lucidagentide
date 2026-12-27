// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-FLEET.L21 (ADR-0846): one host decision for every clone token, typed, saved or from the environment: the
// host the URL parser reads. An address where another reading would give another host is refused before
// anything runs. The auth header reaches git through the environment, never the command line. CI tokens go
// only to their provider's public host or to the host the CI names.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseGitRemote } from "./git_url.ts";
import * as ws from "./workspace.ts";

const SAVED = { LUCID_GIT_PAT_127_0_0_1: "tok1" };
// Loopback port 9: nothing listens, so nothing leaves this machine whatever happens.
const ROWS = [
  "https://127.0.0.1:9?q/widget",
  "https://127.0.0.1:9#f/widget",
  "https://127.0.0.1:9\\widget",
  "https://127.0.0.1:9/acme widget",
];

describe("an address that is not plainly one host", () => {
  let root = "";
  const saved = process.env.LUCID_GIT_PAT_127_0_0_1;
  beforeAll(() => { root = mkdtempSync(join(tmpdir(), "clone-host-decision-")); process.env.LUCID_GIT_PAT_127_0_0_1 = "tok1"; });
  afterAll(() => {
    if (saved === undefined) delete process.env.LUCID_GIT_PAT_127_0_0_1; else process.env.LUCID_GIT_PAT_127_0_0_1 = saved;
    rmSync(root, { recursive: true, force: true });
  });
  for (const [i, url] of ROWS.entries()) {
    test(`is not a remote and gets no saved token: ${url}`, () => {
      expect(parseGitRemote(url)).toBeNull();
      expect(ws.hostTokenForUrl(url, SAVED)).toBeNull();
    });
    test(`is refused before anything runs: ${url}`, async () => {
      const parent = join(root, `p${i}`);
      const r = await ws.cloneWithToken(url, undefined, parent);
      expect(r.ok).toBe(false);
      expect(r.error ?? "").not.toBe("");
      expect(existsSync(parent)).toBe(false);
    });
  }
  test("white space, a control character or a number-only host spelling is not a remote", () => {
    for (const url of ["https://example.org /acme/widget", "https://example.org\t/acme/widget", "https://exa\u0001mple.org/acme/widget", "https://example.org/acme /widget", "https://127.1/acme/widget"]) {
      expect(parseGitRemote(url)).toBeNull();
    }
  });
  test("a plain address still parses", () => {
    expect(parseGitRemote("https://example.org/acme/widget.git")?.host).toBe("example.org");
    expect(parseGitRemote("https://example.org:8443/acme/widget?x=1#y")?.host).toBe("example.org");
    expect(ws.hostTokenForUrl("https://127.0.0.1:9/acme/widget", SAVED)).toBe("tok1");
  });
});

describe("the redirect decision", () => {
  test("comes from git's redirect message, not a number in the address", () => {
    expect(ws.gitSawRedirect("fatal: unable to access 'https://example.org/acme/widget/': The requested URL returned error: 301")).toBe(true);
    expect(ws.gitSawRedirect("fatal: unable to update url base from redirection")).toBe(true);
    expect(ws.gitSawRedirect("fatal: repository 'https://example.org/301/' not found")).toBe(false);
    expect(ws.gitSawRedirect("fatal: unable to access 'https://example.org/302/': The requested URL returned error: 404")).toBe(false);
  });
});

describe("the clone command", () => {
  test("carries the auth header in the environment, never in argv", () => {
    const c = ws.cloneCommand("https://example.org/acme/widget.git", "/dst", "tok1", {});
    const basic = Buffer.from("x-access-token:tok1").toString("base64");
    expect(c.argv).toEqual(["clone", "https://example.org/acme/widget.git", "/dst"]);
    expect(c.argv.join(" ")).not.toContain(basic);
    expect(c.env).toEqual({
      GIT_CONFIG_COUNT: "4",
      GIT_CONFIG_KEY_0: "http.https://example.org/.extraHeader",
      GIT_CONFIG_VALUE_0: `Authorization: Basic ${basic}`,
      GIT_CONFIG_KEY_1: "http.followRedirects",
      GIT_CONFIG_VALUE_1: "false",
      GIT_CONFIG_KEY_2: "http.https://example.org/.followRedirects",
      GIT_CONFIG_VALUE_2: "false",
      GIT_CONFIG_KEY_3: "http.https://example.org/acme/widget.git.followRedirects",
      GIT_CONFIG_VALUE_3: "false",
    });
  });
  test("adds to config entries already in the environment", () => {
    const c = ws.cloneCommand("https://example.org/acme/widget.git", "/dst", "tok1", { GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: "core.askPass", GIT_CONFIG_VALUE_0: "" });
    expect(c.env.GIT_CONFIG_COUNT).toBe("5");
    expect(c.env.GIT_CONFIG_KEY_1).toBe("http.https://example.org/.extraHeader");
  });
  test("without a token is a plain clone", () => {
    expect(ws.cloneCommand("https://example.org/acme/widget.git", "/dst", null, {})).toEqual({ argv: ["clone", "https://example.org/acme/widget.git", "/dst"], env: {} });
  });
});

describe("CI tokens", () => {
  test("go to the provider's public host on its default port only", () => {
    expect(ws.hostTokenForUrl("https://github.com/acme/widget", { GITHUB_TOKEN: "ci" })).toBe("ci");
    expect(ws.hostTokenForUrl("https://github.example.org/acme/widget", { GITHUB_TOKEN: "ci" })).toBeNull();
    expect(ws.hostTokenForUrl("https://github.com:8443/acme/widget", { GITHUB_TOKEN: "ci" })).toBeNull();
    expect(ws.hostTokenForUrl("https://gitlab.example.org/acme/widget", { GITLAB_TOKEN: "ci" })).toBeNull();
  });
  test("go to the host the CI names", () => {
    expect(ws.hostTokenForUrl("https://github.example.org/acme/widget", { GITHUB_TOKEN: "ci", GITHUB_SERVER_URL: "https://github.example.org" })).toBe("ci");
    expect(ws.hostTokenForUrl("https://github.example.org/acme/widget", { GH_TOKEN: "ci", GH_HOST: "github.example.org" })).toBe("ci");
    expect(ws.hostTokenForUrl("https://git.example.org/acme/widget", { GITLAB_TOKEN: "ci", CI_SERVER_URL: "https://git.example.org" })).toBe("ci");
    expect(ws.hostTokenForUrl("https://tfs.example.org/acme/_git/widget", { SYSTEM_ACCESSTOKEN: "ci", SYSTEM_COLLECTIONURI: "https://tfs.example.org/acme/" })).toBe("ci");
  });
});
test("a trailing dot is not a remote", () => { expect(parseGitRemote("https://example.org./acme/widget")).toBeNull(); });
