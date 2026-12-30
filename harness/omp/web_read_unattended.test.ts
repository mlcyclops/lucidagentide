// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.1 Addendum 2 (ADR-0868): `lucid tui` is unattended by default. The web gate then denies at once what LUCID's
// rules leave to a person (no dialog, no engine card), names the host and how the owner allows it, and audits it; a
// host on allowHosts still passes; attended (or the desktop) still waits for the answer. Each case runs in its own
// bun process with a scratch HOME, because the rules read ~/.omp when they load.

import { afterAll, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const GATE = join(import.meta.dir, "web_read_gate.ts");
const homes: string[] = [];
afterAll(() => { for (const h of homes) rmSync(h, { recursive: true, force: true }); });

function home(allowHosts: string[] = []): string {
  const h = mkdtempSync(join(tmpdir(), "lucid-unattended-"));
  homes.push(h);
  mkdirSync(join(h, ".omp"), { recursive: true });
  writeFileSync(join(h, ".omp", "lucid-egress.json"), JSON.stringify({ dangerMode: false, allowHosts, alwaysAskHosts: [] }));
  return h;
}

// Real timers below are the point: the unattended case must return before a slow dialog would, the attended one must
// wait for it. They run in the child process, which exits as soon as the gate answers.
/** Run the gate on an MCP tool call naming `target` (no reader hops, so no DNS) in a child; `script` is the ctx / env setup. */
async function gate(h: string, env: Record<string, string>, script: string): Promise<{ out: { block?: boolean; reason?: string } | null; ms: number; extra: unknown }> {
  const code = `import { webReadGate } from ${JSON.stringify(GATE)};\n${script}\nconst t = Date.now();\nconst out = await webReadGate("mcp__site__open", { url: target }, ctx, process.env);\nconsole.log(JSON.stringify({ out: out ?? null, ms: Date.now() - t, extra: typeof extra === "undefined" ? null : extra }));\nprocess.exit(0);`;
  const p = Bun.spawn(["bun", "-e", code], { env: { PATH: process.env.PATH ?? "", HOME: h, USERPROFILE: h, ...env }, stdout: "pipe", stderr: "pipe" });
  const [stdout, stderr] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);
  const line = stdout.trim().split("\n").pop() ?? "";
  if (!line.startsWith("{")) throw new Error(`gate child failed: ${stderr.slice(-800)}`);
  return JSON.parse(line);
}

test("unattended: a site nobody allowed is denied at once, named, with how to allow it, and audited", async () => {
  const h = home();
  // A dialog that would answer yes after 30 s and an engine URL that never answers: neither may be used.
  const r = await gate(h, { LUCID_WEB_UNATTENDED: "1", LUCID_WEB_READ_URL: "http://127.0.0.1:9/api/agent/web-read?t=" },
    `const target = "https://unlisted.example.ru/page"; let asked = 0; const extra = { get asked() { return asked; } };\nconst ctx = { hasUI: true, ui: { confirm: () => { asked++; return new Promise((r) => setTimeout(() => r(true), 30_000)); } } };`);
  expect(r.out?.block).toBe(true);
  expect(r.ms).toBeLessThan(5_000);
  expect(r.out?.reason).toContain("unlisted.example.ru");
  expect(r.out?.reason).toContain("allowHosts");
  expect(r.out?.reason).toContain("~/.omp/lucid-egress.json");
  expect(r.out?.reason).toContain("--attended");
  const auditDir = join(h, ".omp");
  const audit = readdirSync(auditDir, { recursive: true }).map(String).filter((f) => f.endsWith(".jsonl") || f.endsWith(".ndjson") || f.includes("audit"))
    .map((f) => { try { return readFileSync(join(auditDir, f), "utf8"); } catch { return ""; } }).join("\n");
  expect(audit).toContain("web_read_unattended");
  expect(audit).toContain("unlisted.example.ru");
});

test("unattended: a host on allowHosts passes", async () => {
  const r = await gate(home(["allowed.example.ru"]), { LUCID_WEB_UNATTENDED: "1" }, `const target = "https://allowed.example.ru/x"; const ctx = undefined;`);
  expect(r.out).toBeNull();
});

test("unattended: the CUI lockdown set in the app holds, though nobody passed the app's folder on (ADR-0837)", async () => {
  const h = home(["allowed.example.com"]);
  const appData = process.platform === "win32" ? join(h, "a") : process.platform === "darwin" ? join(h, "Library", "Application Support") : join(h, ".config");
  mkdirSync(join(appData, "lucidagentide-desktop"), { recursive: true });
  writeFileSync(join(appData, "lucidagentide-desktop", "lucid-gui.json"), JSON.stringify({ asksageOnly: true }));
  const r = await gate(h, { LUCID_WEB_UNATTENDED: "1", APPDATA: appData, XDG_CONFIG_HOME: appData }, `const target = "https://allowed.example.com/x"; const ctx = undefined;`);
  expect(r.out?.reason).toContain("CUI lockdown is on");
});

test("attended (no engine): the gate waits for the person's answer and follows it", async () => {
  const r = await gate(home(), { LUCID_WEB_UNATTENDED: "0" },
    `const target = "https://unlisted.example.ru/page"; let asked = 0; const extra = { get asked() { return asked; } };\nconst ctx = { hasUI: true, ui: { confirm: () => { asked++; return new Promise((r) => setTimeout(() => r(true), 800)); } } };`);
  expect(r.out).toBeNull();
  expect(r.ms).toBeGreaterThanOrEqual(700);
  expect(r.extra).toEqual({ asked: 1 });
});

test("desktop path unchanged: without the unattended flag the engine is asked", async () => {
  let hits = 0;
  const srv = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => { hits++; return Response.json({ ok: true, data: { allow: false, reason: "the user said no" } }); } });
  try {
    const r = await gate(home(), { LUCID_INTERJECT_TARGET: "master", LUCID_WEB_READ_URL: `http://127.0.0.1:${srv.port}/api/agent/web-read?t=` }, `const target = "https://unlisted.example.ru/page"; const ctx = undefined;`);
    expect(hits).toBe(1);
    expect(r.out?.reason).toContain("the user said no");
  } finally { srv.stop(true); }
});
