// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The REAL engine (desktop/dev.ts) with a Secret Service that does not answer: `secret-tool` is a script that waits
// for a file. The engine comes up and serves; what needs a saved key waits and says why; nothing about the vault is
// written meanwhile; and once the keyring answers, the agent has the keys. Home, data and workspace are temporary.

import { afterEach, expect, test } from "bun:test";
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { sealEntries, SECRETS_FILE } from "./engine_vault.ts";
import { buildFakeOmp, isolatedHome } from "./scripts/demo_fake_omp.ts";

const REPO = join(import.meta.dir, "..");
const LINUX = process.platform === "linux";
const KEY = "sk-test-KEYRING-0001";
const NOT_YET = "The keyring has not answered yet";

const cleanup: (() => unknown)[] = [];
afterEach(async () => { while (cleanup.length) await cleanup.pop()!(); });

interface Rig { root: string; settings: string; vault: string; open: () => void; stored: () => boolean; child: () => Record<string, string> | null; api: (path: string, body?: unknown) => Promise<any>; bootMs: number }

/** Start the engine over a vault that holds KEY (or over none), with a keyring that answers only after `open()`. */
async function boot(sealed: boolean): Promise<Rig> {
  const root = mkdtempSync(join(tmpdir(), "lucid-keyring-"));
  cleanup.push(() => rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
  const [data, home, ws, bin] = ["data", "home", "ws", "bin"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string, string, string];
  const settings = join(data, "gui.json");
  writeFileSync(settings, JSON.stringify({ workspace: ws }));
  const vault = join(data, "lucid-engine-vault");
  const master = randomBytes(32);
  mkdirSync(vault);
  if (sealed) writeFileSync(join(vault, SECRETS_FILE), JSON.stringify(sealEntries(master, { "key:OPENAI_API_KEY": { ref: "key:OPENAI_API_KEY", label: "OPENAI_API_KEY", kind: "apikey", source: "typed", addedAt: 1, updatedAt: 1, value: KEY } })));
  const go = join(root, "open"), stored = join(root, "stored"), held = join(root, "held");
  if (sealed) writeFileSync(held, master.toString("base64"));
  writeFileSync(join(bin, "secret-tool"), `#!/bin/sh
[ "$1" = store ] && { cat > ${held}; echo x >> ${stored}; exit 0; }
while [ ! -e ${go} ]; do sleep 0.05; done
[ -e ${held} ] && { cat ${held}; exit 0; }
[ "$1" = search ] && exit 0
exit 1
`, { mode: 0o755 });
  writeFileSync(join(bin, "bwrap"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
  const record = `if (process.argv.includes("acp")) require("node:fs").writeFileSync(${JSON.stringify(join(root, "child-"))} + process.pid + ".json", JSON.stringify(process.env));`;
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$|OPENAI_)/i.test(k)) env[k] = v;
  const token = randomBytes(16).toString("hex");
  Object.assign(env, isolatedHome(home), { PORT: "0", LUCID_MAIN_TOKEN: token, LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: buildFakeOmp(join(root, "shim"), REPO, record), LUCID_JOB_OS_TASKS: "0", LUCID_LANE_HOLDERS: "0", LUCID_ENGINE_VAULT_DIR: vault });
  env.PATH = [bin, dirname(process.execPath), env.PATH].join(delimiter);
  const at = Date.now();
  const proc = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdin: "ignore", stdout: "pipe", stderr: Bun.file(join(root, "err.log")) });
  cleanup.push(async () => { writeFileSync(go, ""); proc.kill("SIGKILL"); await proc.exited; });
  let out = "", port = 0;
  const d = new TextDecoder();
  for await (const c of proc.stdout) { out += d.decode(c, { stream: true }); port = Number(/→ http:\/\/localhost:(\d+)\n/.exec(out)?.[1] ?? 0); if (port) break; }
  if (!port) throw new Error(`the engine ended: ${readFileSync(join(root, "err.log"), "utf8")}`);
  return {
    root, settings, vault, bootMs: Date.now() - at,
    open: () => writeFileSync(go, ""), stored: () => existsSync(stored),
    child: () => { const f = readdirSync(root).find((n) => n.startsWith("child-")); return f ? JSON.parse(readFileSync(join(root, f), "utf8")) : null; },
    api: async (path, body) => {
      const r = await fetch(`http://127.0.0.1:${port}${path}`, { method: body ? "POST" : "GET", headers: { "x-lucid-token": token, "content-type": "application/json" }, ...(body ? { body: JSON.stringify(body) } : {}) });
      const t = await r.text();
      try { return JSON.parse(t); } catch { return t; }
    },
  };
}

test.skipIf(!LINUX)("the engine serves while the keyring is silent, and the agent gets the saved keys once it answers", async () => {
  const e = await boot(true);
  expect(e.bootMs).toBeLessThan(10_000);
  const status = (await e.api("/api/vault/list")).data.status;
  expect(status.state).toBe("unreadable");
  expect(status.detail).toContain(NOT_YET);

  // Nothing is written over a vault that cannot be read yet, and no key lands in the settings file.
  const before = readFileSync(join(e.vault, SECRETS_FILE), "utf8");
  const put = await e.api("/api/vault/put", { ref: "key:OPENAI_API_KEY", kind: "apikey", value: "sk-test-OTHER-0002", envName: "OPENAI_API_KEY" });
  expect(put.ok).toBe(false);
  expect(put.error).toContain(NOT_YET);
  expect(readFileSync(join(e.vault, SECRETS_FILE), "utf8")).toBe(before);
  expect(readFileSync(e.settings, "utf8")).not.toContain("sk-test");
  expect(e.stored()).toBe(false);

  // A setting without a secret is saved meanwhile.
  expect((await e.api("/api/settings", { username: "Operator" })).ok).toBe(true);

  let answered = false;
  const chat = e.api("/api/chat", { text: "hello" }).then((t) => { answered = true; return t; });
  await Bun.sleep(1500);
  expect(answered).toBe(false);
  expect(e.child()).toBeNull();
  e.open();
  expect(String(await chat)).not.toContain(NOT_YET);
  expect(e.child()!.OPENAI_API_KEY).toBe(KEY);
  expect((await e.api("/api/vault/list")).data).toMatchObject({ status: { state: "ok" }, entries: [{ ref: "key:OPENAI_API_KEY" }] });
  expect(e.stored()).toBe(false);
}, 90_000);

test.skipIf(!LINUX)("without a vault nothing waits, and a first key makes no master key before the keyring has answered", async () => {
  const e = await boot(false);
  expect(e.bootMs).toBeLessThan(10_000);
  expect(String(await e.api("/api/chat", { text: "hello" }))).not.toContain(NOT_YET);
  const key = { ref: "key:OPENAI_API_KEY", kind: "apikey", value: KEY, envName: "OPENAI_API_KEY" };
  await e.api("/api/vault/list"); // asks the keyring
  expect((await e.api("/api/vault/put", key)).error).toContain(NOT_YET);
  expect(e.stored()).toBe(false);
  expect(existsSync(join(e.vault, SECRETS_FILE))).toBe(false);
  expect(readFileSync(e.settings, "utf8")).not.toContain("sk-test");
  e.open();
  for (const end = Date.now() + 10_000; Date.now() < end && !(await e.api("/api/vault/put", key)).ok;) await Bun.sleep(100);
  expect(e.stored()).toBe(true);
  expect(readFileSync(join(e.vault, SECRETS_FILE), "utf8")).not.toContain(KEY);
}, 90_000);
