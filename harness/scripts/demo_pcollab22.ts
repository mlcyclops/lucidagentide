// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/scripts/demo_pcollab22.ts
//
// P-COLLAB.22 (ADR-0847): hosting a share follows the managed relay policy. Boots the REAL engine from this
// checkout (temp HOME, its own port, a temp LUCID_MANAGED_CONFIG with allowedRelays) and calls the real
// /api/collab/* routes (and a second engine whose policy file is not JSON): a relay outside allowedRelays is refused with the join path's reason (relay host and
// direct peer-to-peer status alike), a listed relay is accepted, and this device's own loopback relay hosts.
//
// Run: bun run harness/scripts/demo_pcollab22.ts

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const REPO = join(import.meta.dir, "..", "..");
let failed = 0;
const check = (cond: boolean, m: string, detail = "") => { if (!cond) failed++; console.log(`  ${cond ? "PASS" : "FAIL"}  ${m}${detail ? ` (${detail})` : ""}`); };

const root = mkdtempSync(join(tmpdir(), "lucid-pcollab22-"));
const home = join(root, "home");
const policy = join(root, "managed.json");
writeFileSync(policy, JSON.stringify({ orgName: "Acme", collab: { allowedRelays: ["relay.corp.example:443"] } }));

const free = (): number => { const s = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response("") }); const p = s.port!; s.stop(true); return p; };
const port = free();
const relayPort = free();
const token = crypto.randomUUID().replaceAll("-", "");

const engine = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], {
  cwd: REPO,
  env: { ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("LUCID_"))), HOME: home, USERPROFILE: home, PORT: String(port), LUCID_MAIN_TOKEN: token, LUCID_MANAGED_CONFIG: policy, LUCID_DATA_ROOT: join(root, "data"), LUCID_RELAY_PORT: String(relayPort) },
  stdout: "pipe",
  stderr: "pipe",
});
let log = "";
const drain = async (s: ReadableStream<Uint8Array>) => { for await (const c of s) log += new TextDecoder().decode(c); };
void drain(engine.stdout);
void drain(engine.stderr);

type Res = { ok: boolean; error?: string; data?: Record<string, unknown> };
const call = async (path: string, body?: unknown): Promise<Res> => {
  const r = await fetch(`http://127.0.0.1:${port}${path}`, {
    method: body === undefined ? "GET" : "POST",
    headers: { "content-type": "application/json", "x-lucid-token": token },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  return (await r.json()) as Res;
};

console.log("== #ADR-0847 P-COLLAB.22: hosting a share follows the managed relay policy (real engine) ==\n");
try {
  const deadline = Date.now() + 90_000;
  let up = false;
  while (!up && Date.now() < deadline && engine.exitCode === null) {
    try { up = (await call("/api/collab/status")).ok; } catch { await Bun.sleep(250); }
  }
  if (!up) throw new Error(`engine did not come up (exit ${engine.exitCode}); log tail: ${log.slice(-800)}`);
  check(true, "the engine boots from this checkout", `pid ${engine.pid}, port ${port}`);

  const JOIN_REASON = "relay relay.example.org is not in the approved relay list (Acme)";
  console.log("\n[1] a relay outside allowedRelays");
  await call("/api/collab/relay", { url: "wss://relay.example.org" });
  const join = await call("/api/collab/join", { link: "wss://relay.example.org/r/abcdefghijklmnop.AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" });
  check(join.error === JOIN_REASON, "the join path refuses it", join.error);
  const start = await call("/api/collab/start", {});
  check(!start.ok && start.error === JOIN_REASON, "/api/collab/start refuses with the join path's reason", start.error);
  const st = await call("/api/collab/status");
  check(st.data?.active === false && !st.data?.roomId, "no share, room or link is left behind");
  check(st.data?.relay === null && st.data?.relayRefused === JOIN_REASON, "/api/collab/status withholds it from the direct peer-to-peer host, same reason", String(st.data?.relayRefused));
  const reask = await call("/api/collab/authorize-host", { wsBase: "wss://relay.example.org" });
  check(!reask.ok && reask.error === JOIN_REASON, "a running direct share asking again on reconnect is refused, same reason", reask.error);

  console.log("\n[2] a listed relay");
  await call("/api/collab/relay", { url: "wss://relay.corp.example" });
  const st2 = await call("/api/collab/status");
  check((st2.data?.relay as { wsBase?: string } | null)?.wsBase === "wss://relay.corp.example" && !st2.data?.relayRefused, "status hands it to the direct host");
  const start2 = await call("/api/collab/start", {});
  check(start2.ok && start2.data?.active === true && String(start2.data?.viewLink ?? "").includes("relay.corp.example"), "/api/collab/start accepts it and mints the links", start2.error);
  check((await call("/api/collab/authorize-host", { wsBase: "wss://relay.corp.example" })).ok, "a direct share's reconnect check passes");

  console.log("\n[2b] the policy file changes while the engine runs");
  writeFileSync(policy, JSON.stringify({ orgName: "Acme", collab: { allowedRelays: ["relay2.corp.example:443"] } }));
  const changed = await call("/api/collab/authorize-host", { wsBase: "wss://relay.corp.example" });
  check(!changed.ok && changed.error === "relay relay.corp.example is not in the approved relay list (Acme)", "the next check of a relay taken off the list is refused, with no restart", changed.error);
  const start2b = await call("/api/collab/start", {});
  check(!start2b.ok && /approved relay list/.test(start2b.error ?? ""), "/api/collab/start follows the changed file too", start2b.error);
  writeFileSync(policy, JSON.stringify({ orgName: "Acme", collab: { allowedRelays: ["relay.corp.example:443"] } }));
  check((await call("/api/collab/authorize-host", { wsBase: "wss://relay.corp.example" })).ok, "with the relay back on the list the check passes again");
  await call("/api/collab/stop", {});

  console.log("\n[3] this device's own relay on loopback (not in allowedRelays)");
  const serve = await call("/api/collab/relay/serve", { enabled: true, host: "127.0.0.1", port: relayPort });
  check(serve.ok, "the embedded relay starts on 127.0.0.1", serve.error);
  const start3 = await call("/api/collab/start", {});
  check(start3.ok && start3.data?.relaySource === "embedded", "hosting through it works", start3.error);
  check((await call("/api/collab/authorize-host", { wsBase: `ws://127.0.0.1:${relayPort}` })).ok, "a direct share through it passes the reconnect check");
  const other = await call("/api/collab/authorize-host", { wsBase: `ws://127.0.0.1:${relayPort + 1}` });
  check(!other.ok && /approved relay list/.test(other.error ?? ""), "another relay on loopback still needs allowedRelays", other.error);
  await call("/api/collab/stop", {});
  await call("/api/collab/relay/serve", { enabled: false });
  const gone = await call("/api/collab/authorize-host", { wsBase: `ws://127.0.0.1:${relayPort}` });
  check(!gone.ok && /approved relay list/.test(gone.error ?? ""), "once this device stops serving, the same address needs allowedRelays", gone.error);

  console.log("\n[4] a saved relay address is ws or wss");
  const bare = await call("/api/collab/relay", { url: "relay.corp.example" });
  check(!bare.ok, "an address without ws:// or wss:// is not saved", bare.error);
} catch (e) {
  failed++;
  console.log(`  FAIL  ${(e as Error).message}`);
} finally {
  engine.kill();
  await engine.exited;
  rmSync(root, { recursive: true, force: true });
}

console.log("\n[5] a policy file that is present but not JSON (its own engine)");
{
  const root2 = mkdtempSync(join(tmpdir(), "lucid-pcollab22b-"));
  const bad = join(root2, "managed.json");
  writeFileSync(bad, "{ not json");
  const port2 = free();
  const token2 = crypto.randomUUID().replaceAll("-", "");
  const engine2 = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], {
    cwd: REPO,
    env: { ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("LUCID_"))), HOME: join(root2, "home"), USERPROFILE: join(root2, "home"), PORT: String(port2), LUCID_MAIN_TOKEN: token2, LUCID_MANAGED_CONFIG: bad, LUCID_DATA_ROOT: join(root2, "data"), LUCID_RELAY_PORT: String(free()) },
    stdout: "ignore",
    stderr: "ignore",
  });
  const call2 = async (path: string, body?: unknown): Promise<Res> => (await (await fetch(`http://127.0.0.1:${port2}${path}`, { method: body === undefined ? "GET" : "POST", headers: { "content-type": "application/json", "x-lucid-token": token2 }, ...(body === undefined ? {} : { body: JSON.stringify(body) }) })).json()) as Res;
  try {
    let up = false;
    for (let i = 0; i < 360 && !up && engine2.exitCode === null; i++) { try { up = (await call2("/api/collab/status")).ok; } catch { await Bun.sleep(250); } }
    check(up, "the engine boots with the unreadable policy");
    await call2("/api/collab/relay", { url: "wss://relay.corp.example" });
    const s = await call2("/api/collab/start", {});
    check(!s.ok && /cannot be read/.test(s.error ?? ""), "/api/collab/start refuses with a reason", s.error);
    const st5 = await call2("/api/collab/status");
    check(st5.data?.relay === null && /cannot be read/.test(String(st5.data?.relayRefused ?? "")), "/api/collab/status withholds the relay with the reason", String(st5.data?.relayRefused));
    const h = await call2("/api/collab/authorize-host", { wsBase: "wss://relay.corp.example" });
    check(!h.ok && /cannot be read/.test(h.error ?? ""), "/api/collab/authorize-host refuses with the reason", h.error);
  } catch (e) { failed++; console.log(`  FAIL  ${(e as Error).message}`); }
  finally { engine2.kill(); await engine2.exited; rmSync(root2, { recursive: true, force: true }); }
}

if (failed) { console.error(`\nP-COLLAB.22 demo: ${failed} check(s) failed.`); process.exit(1); }
console.log("\nP-COLLAB.22 demo complete - hosting is refused over an unlisted relay with the join path's reason, a listed relay hosts, and the loopback embedded relay hosts.");
