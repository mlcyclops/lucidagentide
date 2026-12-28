// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// ADR-R014 against a REAL booted dev.ts engine: its token file and nonce record lie in ~/.lucid-engine and nowhere in
// its data folder, both go when it ends, and an engine that cannot publish them ends only when the lucid CLI started it
// for itself. The page at GET / of an engine the lucid CLI started holds no token. Home and data folder are temporary.

import { afterEach, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { discoveryDir, discoveryPath, engineFilesDir, readDiscovery } from "./engine_discovery.ts";
import { isolatedHome, POSIX_MODES, POSIX_SIGNALS } from "./scripts/demo_fake_omp.ts";

const REPO = join(import.meta.dir, "..");
const cleanup: (() => unknown)[] = [];
afterEach(async () => { for (const c of cleanup.splice(0).reverse()) await c(); });

interface Home { root: string; home: string; data: string }
function newHome(): Home {
  const root = mkdtempSync(join(tmpdir(), "lucid-token-folder-"));
  cleanup.push(() => rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
  const [home, data] = ["home", "data"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string];
  return { root, home, data };
}

/** Start an engine on `h`; `up` resolves once it answers /api/health and throws when it ends before that. */
function boot(h: Home, more: Record<string, string> = {}) {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
  const probe = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() });
  const port = probe.port!;
  probe.stop(true);
  Object.assign(env, isolatedHome(h.home), { PORT: String(port), LUCID_DATA_ROOT: h.data, LUCID_OMP_BIN: join(h.root, "no-omp"), LUCID_JOB_OS_TASKS: "0", ...more });
  const proc = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdin: "ignore", stdout: "ignore", stderr: "pipe" });
  cleanup.push(async () => { proc.kill("SIGKILL"); await proc.exited; });
  let err = "";
  const drained = (async () => { const d = new TextDecoder(); for await (const c of proc.stderr) err += d.decode(c, { stream: true }); })();
  const up = async (): Promise<void> => {
    const deadline = Date.now() + 60_000;
    while (Date.now() < deadline && proc.exitCode === null) {
      try { if ((await fetch(`http://127.0.0.1:${port}/api/health`)).ok) return; } catch { /* not listening yet */ }
      await Bun.sleep(200); // a real engine boots: there is no event to await
    }
    throw new Error(`the engine did not come up (exit=${proc.exitCode}):\n${err.slice(-2000)}`);
  };
  return { proc, port, up, err: async () => { if (proc.exitCode !== null) await drained; return err; } };
}

test("an engine writes its token files into ~/.lucid-engine alone, and removes them and their folder on SIGTERM", async () => {
  const h = newHome();
  const e = boot(h);
  await e.up();
  const dir = discoveryDir({ LUCID_DATA_ROOT: h.data }, h.home);
  expect(readdirSync(h.data).filter((n) => n.startsWith("engine-"))).toEqual([]);
  const files = [`engine-discovery-${e.port}.json`, `engine-nonce-${e.port}.json`];
  expect(readdirSync(dir).sort()).toEqual(files);
  if (POSIX_MODES) {
    for (const d of [engineFilesDir(h.home), dir]) expect(statSync(d).mode & 0o777).toBe(0o700);
    for (const f of files) expect(statSync(join(dir, f)).mode & 0o777).toBe(0o600);
  }
  if (!POSIX_SIGNALS) return;
  e.proc.kill("SIGTERM");
  await e.proc.exited;
  expect(existsSync(dir)).toBe(false);
}, 90_000);

test("an engine the lucid CLI started for itself exits with 1 when the folder cannot be made, and names it", async () => {
  const h = newHome();
  writeFileSync(engineFilesDir(h.home), "");
  const e = boot(h, { LUCID_CLI_SPAWNED: "1" });
  expect(await e.proc.exited).toBe(1);
  expect(await e.err()).toContain(engineFilesDir(h.home));
}, 90_000);

test("any other engine keeps running when the folder cannot be made", async () => {
  const h = newHome();
  writeFileSync(engineFilesDir(h.home), "");
  const e = boot(h);
  await e.up();
  expect(e.proc.exitCode).toBeNull();
  expect(await e.err()).toContain(engineFilesDir(h.home));
}, 90_000);

test.each([false, true])("with a link in the folder's place nothing is written through it (nonce folder named: %p)", async (named) => {
  const h = newHome();
  const [target, shared] = [join(h.root, "elsewhere"), join(h.root, "shared")];
  mkdirSync(target);
  symlinkSync(target, engineFilesDir(h.home), "junction");
  const e = boot(h, named ? { LUCID_DISCOVERY_NONCE_DIR: shared } : {});
  await e.up();
  expect(readdirSync(target)).toEqual([]);
  if (named) expect(readdirSync(shared)).toEqual([`engine-nonce-${e.port}.json`]);
}, 90_000);

/** GET / of a new engine started with `more`, and the UI token from its discovery file. */
async function page(more: Record<string, string>): Promise<{ html: string; token: string }> {
  const h = newHome();
  const e = boot(h, more);
  await e.up();
  const res = await fetch(`http://127.0.0.1:${e.port}/`);
  expect(res.status).toBe(200);
  const token = readDiscovery(discoveryPath(discoveryDir({ LUCID_DATA_ROOT: h.data }, h.home), e.port))!.token;
  return { html: await res.text(), token };
}

test.each(["LUCID_CLI_SPAWNED", "LUCID_TUI_SPAWNED"])("the page of an engine started with %s=1 holds no UI token", async (name) => {
  const { html, token } = await page({ [name]: "1" });
  expect(html).toContain("</head>");
  expect(html).not.toContain('name="lucid-token"');
  expect(html).not.toContain(token);
}, 90_000);
