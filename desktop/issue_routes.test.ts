// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-ISSUE.1 (ADR-0784): the Issues routes over fake gh, fetch and vault edges. What matters: an unconfigured
// source (no gh, gh signed out, no GitHub remote, no Linear key) answers a STATE with a plain message, never an
// error; gh is asked for the workspace's own repo with the panel's filters; the Linear key travels only in the
// Authorization header and never comes back out; Start lane's plan is scanned and fenced, and a blocking scan
// refuses it; and the issue-to-lane link persists and reads back as live or ended.

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { UNTRUSTED_END, UNTRUSTED_START } from "../harness/prompt/assembler.ts";
import type { SecurityEventInput } from "./audit_export.ts";
import { handleIssueRoutes, readIssueLinks, writeIssueLink, type GhResult, type IssueRouteDeps } from "./issue_routes.ts";
import type { IssueListReply, IssueStartPlan } from "./issue_tracker.ts";

const FIX = join(import.meta.dir, "scripts", "fixtures", "issue_gh");
const text = (name: string): string => readFileSync(join(FIX, name), "utf8");
const TOKEN = "ui-token";
const KEY = "lin_api_abcdefghijklmnopqrstuvwxyz0123456789";

let root = "";
let ghCalls: string[][] = [];
let events: SecurityEventInput[] = [];
let vaultKey: string | undefined;

beforeEach(() => { root = mkdtempSync(join(tmpdir(), "lucid-issues-")); ghCalls = []; events = []; vaultKey = undefined; });
afterEach(() => { rmSync(root, { recursive: true, force: true }); });

const GH_OK: Record<string, string> = { "issue list": text("issue_list.json"), "pr list": text("pr_list.json"), "issue view": text("issue_view_42.json"), "pr view": text("pr_view_7.json") };
function fakeGh(over: Partial<Record<"auth" | "list", GhResult>> = {}) {
  return async (args: string[]): Promise<GhResult> => {
    ghCalls.push(args);
    if (args[0] === "auth") return over.auth ?? { missing: false, code: 0, out: "", err: "" };
    if (args[1] === "list" && over.list) return over.list;
    const out = GH_OK[`${args[0]} ${args[1]}`];
    return out ? { missing: false, code: 0, out, err: "" } : { missing: false, code: 1, out: "", err: "unknown command" };
  };
}

function linearFetch(answers: Record<string, string>, seen: { auth: string[] } = { auth: [] }): typeof fetch {
  return (async (_url: string | URL | Request, init?: RequestInit) => {
    const headers = new Headers(init?.headers);
    seen.auth.push(headers.get("authorization") ?? "");
    const body = String(init?.body ?? "");
    const which = body.includes("LucidViewer") ? "viewer" : body.includes("LucidIssues") ? "issues" : "issue";
    return new Response(answers[which] ?? "{}", { status: 200, headers: { "content-type": "application/json" } });
  }) as typeof fetch;
}

function deps(over: Partial<IssueRouteDeps> = {}): IssueRouteDeps {
  return {
    uiToken: TOKEN,
    workspace: () => join(root, "ws"),
    dataRoot: root,
    scan: async () => ({ block: false, reason: "clean" }),
    lanes: async () => [{ id: "lane-live0001" }],
    gh: fakeGh(),
    originUrl: async () => "git@github.com:acme/sample-platform.git",
    fetchImpl: linearFetch({}),
    vault: { get: () => vaultKey, put: (k) => { vaultKey = k; }, del: () => { const had = vaultKey !== undefined; vaultKey = undefined; return had; } },
    emit: (e) => { events.push(e); },
    policy: () => ({ allowed: true, by: null, reason: "" }),
    ...over,
  };
}

async function call<T>(d: IssueRouteDeps, path: string, body?: unknown, token = TOKEN): Promise<{ status: number; ok: boolean; data?: T; error?: string; raw: string }> {
  const url = `http://127.0.0.1:7834${path}`;
  const req = body === undefined
    ? new Request(url, { headers: { "x-lucid-token": token } })
    : new Request(url, { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify(body) });
  const res = await handleIssueRoutes(req, new URL(url).pathname, d);
  if (!res) throw new Error(`no route for ${path}`);
  const raw = await res.text();
  const j = JSON.parse(raw) as { ok: boolean; data?: T; error?: string };
  return { status: res.status, raw, ...j };
}

describe("unconfigured states answer a status and a message", () => {
  test("a workspace without a GitHub origin", async () => {
    const r = await call<IssueListReply>(deps({ originUrl: async () => "" }), "/api/issues?source=github");
    expect(r.data).toMatchObject({ source: "github", status: "no-repo", items: [] });
    expect(r.data!.message).toContain("no GitHub origin remote");
    expect(ghCalls).toEqual([]);
  });

  test("gh not installed, and gh signed out", async () => {
    const missing = await call<IssueListReply>(deps({ gh: fakeGh({ auth: { missing: true, code: -1, out: "", err: "" } }) }), "/api/issues?source=github");
    expect(missing.data).toMatchObject({ status: "no-gh" });
    expect(missing.data!.message).toContain("cli.github.com");
    const signedOut = await call<IssueListReply>(deps({ gh: fakeGh({ auth: { missing: false, code: 1, out: "", err: "not logged in" } }) }), "/api/issues?source=github");
    expect(signedOut.data).toMatchObject({ status: "no-auth" });
    expect(signedOut.data!.message).toContain("gh auth login");
  });

  test("no Linear key", async () => {
    const r = await call<IssueListReply>(deps(), "/api/issues?source=linear");
    expect(r.data).toMatchObject({ source: "linear", status: "no-key", items: [] });
    expect(r.data!.message).toContain("OS-encrypted LUCID vault");
  });

  test("a gh failure while listing is an error state that says why", async () => {
    const r = await call<IssueListReply>(deps({ gh: fakeGh({ list: { missing: false, code: 1, out: "", err: "HTTP 404: Not Found\n" } }) }), "/api/issues?source=github");
    expect(r.data).toMatchObject({ status: "error", repo: "acme/sample-platform" });
    expect(r.data!.message).toContain("HTTP 404: Not Found");
  });
});

describe("listing", () => {
  test("GitHub: the workspace repo with the panel's filters; issues and PRs newest first; links read live or ended", async () => {
    writeIssueLink(root, "github:acme/sample-platform:issue:42", { laneId: "lane-live0001", name: "#42 Fix", branch: "lucid/gh-42-fix", at: 1 });
    writeIssueLink(root, "github:acme/sample-platform:issue:41", { laneId: "lane-gone0002", name: "#41 Dark", branch: "lucid/gh-41-dark", at: 2 });
    const r = await call<IssueListReply>(deps(), "/api/issues?source=github&state=all&mine=1");
    expect(r.data!.status).toBe("ready");
    expect(r.data!.repo).toBe("acme/sample-platform");
    const list = ghCalls.find((a) => a[0] === "issue" && a[1] === "list")!;
    expect(list).toEqual(expect.arrayContaining(["--repo", "acme/sample-platform", "--state", "all", "--assignee", "@me"]));
    expect(ghCalls.find((a) => a[0] === "auth")).toEqual(["auth", "status", "--hostname", "github.com"]);
    const items = r.data!.items;
    expect(items[0]!.key).toBe("#7");
    expect(items.find((i) => i.id === "42" && i.kind === "issue")!.lane).toEqual({ id: "lane-live0001", name: "#42 Fix", branch: "lucid/gh-42-fix", live: true });
    expect(items.find((i) => i.id === "41")!.lane!.live).toBe(false);
    expect(events.every((e) => e.category === "egress" && e.tool === "gh")).toBe(true);
  });

  test("an unknown state reads as open; assigned-to-me off sends no assignee", async () => {
    await call<IssueListReply>(deps(), "/api/issues?source=github&state=bogus");
    const list = ghCalls.find((a) => a[0] === "pr" && a[1] === "list")!;
    expect(list[list.indexOf("--state") + 1]).toBe("open");
    expect(list).not.toContain("--assignee");
  });

  test("Linear: the key goes only in the Authorization header and never comes back", async () => {
    vaultKey = KEY;
    const seen = { auth: [] as string[] };
    const d = deps({ fetchImpl: linearFetch({ viewer: text("linear_viewer.json"), issues: text("linear_issues.json") }, seen) });
    const r = await call<IssueListReply>(d, "/api/issues?source=linear&team=team-eng&mine=1");
    expect(r.data).toMatchObject({ status: "ready", viewer: "Octo Me" });
    expect(r.data!.teams!.map((t) => t.key)).toEqual(["DES", "ENG"]);
    expect(r.data!.items.map((i) => i.key)).toEqual(["ENG-123", "ENG-99"]);
    expect(seen.auth).toEqual([KEY, KEY]);
    expect(r.raw).not.toContain(KEY);
    expect(JSON.stringify(events)).not.toContain(KEY);
  });

  test("Linear refusing the stored key is an error state, not a crash", async () => {
    vaultKey = KEY;
    const r = await call<IssueListReply>(deps({ fetchImpl: linearFetch({ viewer: text("linear_auth_error.json"), issues: text("linear_auth_error.json") }) }), "/api/issues?source=linear");
    expect(r.data).toMatchObject({ status: "error", items: [] });
    expect(r.data!.message).toContain("did not accept the API key");
  });
});

describe("Start lane", () => {
  test("prepare re-reads the issue and returns a scanned, fenced plan", async () => {
    const scanned: string[] = [];
    const r = await call<IssueStartPlan>(deps({ scan: async (t) => { scanned.push(t); return { block: false, reason: "clean" }; } }), "/api/issues/prepare", { source: "github", kind: "issue", id: "42" });
    expect(r.ok).toBe(true);
    const plan = r.data!;
    expect(plan).toMatchObject({ key: "#42", mapKey: "github:acme/sample-platform:issue:42", name: "#42 Fix the login redirect loop after a session expires", branch: "lucid/gh-42-fix-the-login-redirect-loop-after-a", cwd: join(root, "ws") });
    expect(ghCalls.find((a) => a[1] === "view")).toEqual(["issue", "view", "42", "--repo", "acme/sample-platform", "--json", expect.any(String)]);
    const body = "redirects back to /login forever";
    expect(plan.prompt.indexOf(body)).toBeGreaterThan(plan.prompt.indexOf(UNTRUSTED_START));
    expect(plan.prompt.indexOf(body)).toBeLessThan(plan.prompt.indexOf(UNTRUSTED_END));
    expect(scanned[0]).toContain(body);
  });

  test("Linear: Linear's branch name is the lane's branch", async () => {
    vaultKey = KEY;
    const r = await call<IssueStartPlan>(deps({ fetchImpl: linearFetch({ issue: text("linear_issue.json") }) }), "/api/issues/prepare", { source: "linear", kind: "issue", id: "9b1f7c2e-1111-4a5b-9c0d-000000000123" });
    expect(r.data).toMatchObject({ key: "ENG-123", branch: "octo/eng-123-crash-when-saving-an-empty-draft", name: "ENG-123 Crash when saving an empty draft" });
  });

  test("a blocking scan refuses the start; a bad id never reaches gh", async () => {
    const blocked = await call<IssueStartPlan>(deps({ scan: async () => ({ block: true, reason: "quarantined: zero-width" }) }), "/api/issues/prepare", { source: "github", kind: "issue", id: "42" });
    expect(blocked.status).toBe(422);
    expect(blocked.error).toContain("did not pass the security scan");
    // S5 (#885): the block is audited like every scanner block.
    expect(events.filter((e) => e.category === "scanner")).toEqual([expect.objectContaining({ type: "scanner_block", decision: "block", tool: "issues", reason: expect.stringContaining("#42") })]);
    ghCalls = [];
    const bad = await call<IssueStartPlan>(deps(), "/api/issues/prepare", { source: "github", kind: "issue", id: "42; rm -rf /" });
    expect(bad.status).toBe(400);
    expect(ghCalls).toEqual([]);
  });

  test("link persists the issue-to-lane mapping; a malformed link is refused", async () => {
    const ok = await call(deps(), "/api/issues/link", { mapKey: "github:acme/sample-platform:pr:7", laneId: "lane-abc12345", name: "#7 Add retry", branch: "lucid/pr-7-add-retry" });
    expect(ok.ok).toBe(true);
    expect(readIssueLinks(root)["github:acme/sample-platform:pr:7"]).toMatchObject({ laneId: "lane-abc12345", branch: "lucid/pr-7-add-retry" });
    const bad = await call(deps(), "/api/issues/link", { mapKey: "github:acme/sample-platform:pr:7", laneId: "lane-abc12345", name: "x", branch: "../oops" });
    expect(bad.status).toBe(400);
  });
});

describe("the Linear key", () => {
  test("saved only after Linear accepts it; the reply carries the viewer, never the key", async () => {
    const r = await call<{ viewer: string }>(deps({ fetchImpl: linearFetch({ viewer: text("linear_viewer.json") }) }), "/api/issues/linear/key", { key: `  ${KEY}  ` });
    expect(r.data).toEqual({ viewer: "Octo Me" });
    expect(vaultKey).toBe(KEY);
    expect(r.raw).not.toContain(KEY);
  });

  test("a key Linear refuses, or one that is not a key, is never stored", async () => {
    const refused = await call(deps({ fetchImpl: linearFetch({ viewer: text("linear_auth_error.json") }) }), "/api/issues/linear/key", { key: KEY });
    expect(refused.status).toBe(400);
    const junk = await call(deps(), "/api/issues/linear/key", { key: "short" });
    expect(junk.status).toBe(400);
    expect(vaultKey).toBeUndefined();
  });

  // #885: real sockets. The "Linear" endpoint answers 302 to a second local server; with the fetch the route makes,
  // the second server must never see a request, so the key never reaches the host a redirect names.
  test("a redirect from Linear is refused, never followed with the key", async () => {
    const leaked: string[] = [];
    const sink = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: (r) => { leaked.push(r.headers.get("authorization") ?? "(none)"); return new Response(text("linear_viewer.json"), { headers: { "content-type": "application/json" } }); } });
    const hop = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response(null, { status: 302, headers: { location: `http://127.0.0.1:${sink.port}/graphql` } }) });
    try {
      const viaHop = ((_url: string | URL | Request, init?: RequestInit) => fetch(`http://127.0.0.1:${hop.port}/graphql`, init)) as typeof fetch;
      const saved = await call(deps({ fetchImpl: viaHop }), "/api/issues/linear/key", { key: KEY });
      expect(saved.status).toBe(400);
      expect(vaultKey).toBeUndefined();
      vaultKey = KEY;
      const listed = await call<IssueListReply>(deps({ fetchImpl: viaHop }), "/api/issues?source=linear");
      expect(listed.data?.status).toBe("error");
      expect(leaked).toEqual([]);
    } finally {
      hop.stop(true);
      sink.stop(true);
    }
  });

  test("forget removes it", async () => {
    vaultKey = KEY;
    const r = await call<{ forgotten: boolean }>(deps(), "/api/issues/linear/forget", {});
    expect(r.data).toEqual({ forgotten: true });
    expect(vaultKey).toBeUndefined();
  });
});

describe("the regulated gate", () => {
  /** Refuses only `off`; records what was asked. */
  function gate(off: string, asked: { feature: string; host: string | null | undefined }[] = []): IssueRouteDeps["policy"] {
    return (feature, _tool, target) => {
      asked.push({ feature, host: target?.host });
      return feature === off ? { allowed: false, by: "lockdown", reason: `gate-reason-${feature}` } : { allowed: true, by: null, reason: "" };
    };
  }
  function countingFetch(): { calls: number; impl: typeof fetch } {
    const c = { calls: 0, impl: null as unknown as typeof fetch };
    const inner = linearFetch({ viewer: text("linear_viewer.json"), issues: text("linear_issues.json"), issue: text("linear_issue.json") });
    c.impl = (async (u: string | URL | Request, i?: RequestInit) => { c.calls++; return inner(u, i); }) as typeof fetch;
    return c;
  }

  test("GitHub refused: no gh call, the reason is the source's state, and Linear still lists", async () => {
    vaultKey = KEY;
    const asked: { feature: string; host: string | null | undefined }[] = [];
    const f = countingFetch();
    const d = deps({ policy: gate("github", asked), fetchImpl: f.impl });
    const list = await call<IssueListReply>(d, "/api/issues?source=github");
    expect(list.data?.status).toBe("blocked");
    expect(list.data?.message).toContain("gate-reason-github");
    const start = await call(d, "/api/issues/prepare", { source: "github", kind: "issue", id: "42" });
    expect(start.ok).toBe(false);
    expect(start.error).toContain("gate-reason-github");
    expect(ghCalls).toHaveLength(0);
    expect(asked.find((a) => a.feature === "github")?.host).toBe("api.github.com");
    const lin = await call<IssueListReply>(d, "/api/issues?source=linear");
    expect(lin.data?.status).toBe("ready");
    expect(f.calls).toBeGreaterThan(0);
  });

  test("Linear refused: no request leaves for listing, starting or saving a key, and GitHub still lists", async () => {
    vaultKey = KEY;
    const asked: { feature: string; host: string | null | undefined }[] = [];
    const f = countingFetch();
    const d = deps({ policy: gate("linear", asked), fetchImpl: f.impl });
    const list = await call<IssueListReply>(d, "/api/issues?source=linear");
    expect(list.data?.status).toBe("blocked");
    expect(list.data?.message).toContain("gate-reason-linear");
    const start = await call(d, "/api/issues/prepare", { source: "linear", kind: "issue", id: "9b1f7c2e-1111-4a5b-9c0d-000000000123" });
    expect(start.ok).toBe(false);
    expect(start.error).toContain("gate-reason-linear");
    vaultKey = undefined;
    const save = await call(d, "/api/issues/linear/key", { key: KEY });
    expect(save.ok).toBe(false);
    expect(save.error).toContain("gate-reason-linear");
    expect(vaultKey).toBeUndefined();
    expect(f.calls).toBe(0);
    expect(asked.filter((a) => a.feature === "linear").every((a) => a.host === "api.linear.app")).toBe(true);
    const gh = await call<IssueListReply>(d, "/api/issues?source=github");
    expect(gh.data?.status).toBe("ready");
  });
});

test("the UI token is required, and other paths are not this module's", async () => {
  expect((await call(deps(), "/api/issues?source=github", undefined, "agent-token")).status).toBe(403);
  expect(await handleIssueRoutes(new Request("http://127.0.0.1/api/fleet/status"), "/api/fleet/status", deps())).toBeNull();
});
