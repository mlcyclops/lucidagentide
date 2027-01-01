// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The REAL engine (desktop/dev.ts) behind the front door while the group "knowledge" goes to the Rust engine and comes
// back, ten times, with writes that never pause: every confirmed one must be there at the end. Home, data root and
// workspace are temporary folders and the agent is the house fake one. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_owner_switch.ts BINARY'

import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { handoffLine } from "../../../../desktop/engine_handoff.ts";
import { buildFakeOmp, isolatedHome } from "../../../../desktop/scripts/demo_fake_omp.ts";

const REPO = join(import.meta.dir, "..", "..", "..", "..");
const BINARY = process.argv[2];
if (!BINARY) throw new Error("usage: bun real_owner_switch.ts <lucid-engine-rs>");
const TIMES = 10;
const UI = "ui".padEnd(64, "0");
const check = (what: string, ok: unknown, detail: unknown = ""): void => {
  if (!ok) throw new Error(`FAIL: ${what} ${JSON.stringify(detail)}`);
  console.log(`  ok  ${what}`);
};

const root = mkdtempSync(join(tmpdir(), "lucid-owner-switch-"));
const [data, home, ws, bin] = ["data", "home", "ws", "bin"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string, string, string];
const settings = join(data, "gui.json");
writeFileSync(settings, JSON.stringify({ workspace: ws }));
writeFileSync(join(bin, "bwrap"), "#!/bin/sh\nexit 1\n", { mode: 0o755 }); // the fake agent needs this checkout and bun
const env: Record<string, string> = {};
for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
Object.assign(env, isolatedHome(home), {
  LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: buildFakeOmp(join(root, "shim"), REPO), LUCID_JOB_OS_TASKS: "0",
  LUCID_ENGINE_HANDOFF: "stdin", PATH: [bin, dirname(process.execPath), env.PATH].join(delimiter),
});
const probe = createServer();
await new Promise<void>((done) => probe.listen(0, "127.0.0.1", done));
const port = (probe.address() as AddressInfo).port;
await new Promise((done) => probe.close(done));

const owners = join(root, "owners.json");
writeFileSync(owners, "{}");
const door = Bun.spawn([BINARY, "--port", String(port), "--owners", owners, "--engine-folder", REPO, "--", process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: root, env, stdin: "pipe", stdout: "ignore", stderr: Bun.file(join(root, "log")) });
door.stdin.write(handoffLine({ mainToken: UI }));
await door.stdin.flush();
const ask = (method: string, path: string, body?: string | Uint8Array, headers: Record<string, string> = {}): Promise<Response> =>
  fetch(`http://127.0.0.1:${port}${path}`, { method, headers: { "x-lucid-token": UI, "content-type": "application/json", ...headers }, body, signal: AbortSignal.timeout(30_000) });
const until = async (what: string, probe: () => Promise<boolean>): Promise<number> => {
  const began = performance.now();
  while (performance.now() - began < 60_000) { if (await probe().catch(() => false)) return performance.now() - began; await Bun.sleep(10); }
  throw new Error(`timed out waiting for ${what}`);
};
const knowledge = async (): Promise<number> => (await ask("GET", "/api/kgw/targets")).status;
const change = async (to: object, status: number): Promise<number> => {
  writeFileSync(owners, JSON.stringify(to));
  door.stdin.write("owners\n");
  await door.stdin.flush();
  await until("the change", async () => (await knowledge()) === status);
  // The engine is back for everything else.
  return until("the engine", async () => (await ask("GET", "/api/health")).ok);
};
const chat = async (): Promise<boolean> => (await (await ask("POST", "/api/chat", JSON.stringify({ text: "hello" }))).text()).includes('"done"');

try {
  await until("the engine", async () => (await ask("GET", "/api/health")).ok);
  check("a chat before", await chat());
  const confirmed: string[] = [];
  const answers: Record<string, number> = {};
  let n = 0;
  let done = false;
  let longest = 0;
  const writer = async (): Promise<void> => {
    while (!done) {
      const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, ...new TextEncoder().encode(`picture ${++n}`)]);
      const r = await ask("POST", "/api/kgw/asset", png, { "x-kgw-kind": "image" });
      const reply = await r.json() as { ok: boolean; code?: string; data?: { asset: { id: string } } };
      const kind = reply.ok ? "confirmed" : (reply.code ?? "refused");
      answers[kind] = (answers[kind] ?? 0) + 1;
      if (reply.ok) confirmed.push(reply.data!.asset.id);
      await Bun.sleep(8);
    }
  };
  // How long the other groups are away at a change.
  const other = async (): Promise<void> => {
    for (let last = performance.now(); !done; await Bun.sleep(10)) {
      if ((await ask("GET", "/api/health")).ok) { longest = Math.max(longest, performance.now() - last); last = performance.now(); }
    }
  };
  const busy = [writer(), writer(), writer(), other()];
  for (let i = 0; i < TIMES; i++) {
    await Bun.sleep(150);
    await change({ knowledge: "rust" }, 501);
    await change({}, 200);
  }
  await Bun.sleep(150);
  done = true;
  await Promise.all(busy);
  console.log(`  ${TIMES} times there and back, ${JSON.stringify(answers)}, the engine was away for at most ${Math.round(longest)} ms`);
  const kept = new Set((await (await ask("GET", "/api/kgw/assets")).json() as { data: { assets: { id: string }[] } }).data.assets.map((a) => a.id));
  check(`each of the ${confirmed.length} confirmed writes is there`, confirmed.length > 100 && confirmed.every((id) => kept.has(id)), confirmed.filter((id) => !kept.has(id)));
  check("no other one is there without an error that said it might", kept.size - confirmed.length <= (answers.engine_no_answer ?? 0), [kept.size, confirmed.length]);
  check("a chat after", await chat());
  const internal = await fetch(`http://127.0.0.1:${port}/internal/session`, { method: "POST", headers: { "x-lucid-internal": UI, "content-type": "application/json" }, body: "{}" });
  check("the public port passes no internal call on", internal.status === 403);
  door.kill("SIGTERM");
  check("it ends well", (await door.exited) === 0);
  console.log("\nall passed");
} catch (e) {
  console.error(readFileSync(join(root, "log"), "utf8").slice(-4000));
  throw e;
} finally {
  door.kill("SIGKILL");
  await door.exited;
  rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
}
