// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.1: TuiClients binds a client to its pid and that process's start time, knows its clients by registration,
// hands out no beat, grant, web-read or git URL, and reports when the last client left.

import { expect, test } from "bun:test";
import { processStartIdAsync } from "./lane_holder.ts";
import { ownPidAlive, TuiClients, type TuiAttachDeps } from "./tui_attach.ts";

function setup(over: Partial<TuiAttachDeps> = {}) {
  const registered = new Map<string, unknown>();
  const procs = new Map<number, string>([[4242, "start-a"]]);
  let empty = 0;
  let startReads = 0;
  const deps: TuiAttachDeps = {
    channels: { register: (id, k) => registered.set(id, k), forget: (id) => registered.delete(id) },
    pidAlive: (pid) => procs.has(pid),
    startId: async (pid) => { startReads++; return procs.get(pid) ?? null; },
    engineEnv: () => ({
      LUCID_KB_RETRIEVE_URL: "http://127.0.0.1:1/api/kb/retrieve?t=AGENT",
      LUCID_STREAM_BEAT_URL: "http://127.0.0.1:1/api/agent/beat?t=AGENT",
      LUCID_SANDBOX_GRANT_URL: "http://127.0.0.1:1/api/sandbox/grant?t=AGENT",
      LUCID_GIT_URL: "http://127.0.0.1:1/api/git/exec?t=AGENT",
      LUCID_WEB_READ_URL: "http://127.0.0.1:1/api/agent/web-read?t=AGENT",
      LUCID_SOMETHING_ELSE_URL: "http://127.0.0.1:1/x?t=AGENT",
    }),
    endpointFile: () => null,
    capabilities: () => ({ browser: false, secretIntake: false, creator: false, codeGraphAgent: false }),
    audit: () => {},
    onEmpty: () => { empty++; },
    ...over,
  };
  return { tc: new TuiClients(deps), registered, procs, empty: () => empty, startReads: () => startReads };
}

async function attached(tc: TuiClients, pid: number): Promise<string> {
  const r = await tc.attach(pid);
  if ("error" in r) throw new Error(r.error);
  return r.clientId;
}

test("env: listed vars only, t emptied, no beat / grant / web-read / git URL", async () => {
  const { tc } = setup();
  const r = await tc.attach(4242);
  if ("error" in r) throw new Error(r.error);
  expect(r.env.LUCID_KB_RETRIEVE_URL).toBe("http://127.0.0.1:1/api/kb/retrieve?t=");
  for (const k of ["LUCID_STREAM_BEAT_URL", "LUCID_SANDBOX_GRANT_URL", "LUCID_GIT_URL", "LUCID_WEB_READ_URL", "LUCID_SOMETHING_ELSE_URL"]) expect(r.env[k]).toBeUndefined();
  expect(Object.values(r.env).some((v) => v.includes("AGENT"))).toBe(false);
});

test("the request path never reads the start time; the sweep catches a reused pid and frees its key", async () => {
  const { tc, registered, procs, startReads } = setup();
  const id = await attached(tc, 4242);
  const reads = startReads();
  procs.set(4242, "start-b");
  expect(tc.alive(id)).toBe(true); // kill(pid, 0) only
  expect(startReads()).toBe(reads);
  await tc.sweep();
  expect(tc.alive(id)).toBe(false);
  expect(registered.has(id)).toBe(false);
  expect(tc.isTui(id)).toBe(false);
});

test("the sweep fails closed when the start time cannot be read", async () => {
  const procs = new Map<number, string>([[4242, "s"]]);
  let readable = true;
  const { tc } = setup({ pidAlive: (p) => procs.has(p), startId: async (p) => (readable ? procs.get(p) ?? null : null) });
  await attached(tc, 4242);
  readable = false;
  await tc.sweep();
  expect(tc.size).toBe(0);
});

test("a gone pid ends the client on the request path", async () => {
  const { tc, procs } = setup();
  const id = await attached(tc, 4242);
  procs.delete(4242);
  expect(tc.alive(id)).toBe(false);
});

test("unreadable start time at attach is refused", async () => {
  const { tc } = setup({ startId: async () => null });
  expect(await tc.attach(4242)).toMatchObject({ status: 409 });
});

test("isTui is by registration, not by the tui- prefix", () => {
  const { tc } = setup();
  expect(tc.isTui("tui-0123456789abcdef")).toBe(false);
});

test("onEmpty fires when the last client leaves, not before", async () => {
  const { tc, procs, empty } = setup();
  procs.set(5000, "s5");
  const a = await attached(tc, 4242);
  await attached(tc, 5000);
  tc.detach(a);
  expect(empty()).toBe(0);
  procs.delete(5000);
  await tc.sweep();
  expect(empty()).toBe(1);
});

test("ownPidAlive: own process yes, pid 1 (another user's) no", () => {
  expect(ownPidAlive(process.pid)).toBe(true);
  if (process.platform !== "win32" && pid1IsForeign()) expect(ownPidAlive(1)).toBe(false);
});

test("processStartIdAsync: stable for a live process, null for a gone pid", async () => {
  const a = await processStartIdAsync(process.pid);
  expect(a).not.toBeNull();
  expect(await processStartIdAsync(process.pid)).toBe(a);
  const p = Bun.spawn(["true"]);
  await p.exited;
  expect(await processStartIdAsync(p.pid)).toBeNull();
});

/** Whether pid 1 belongs to another user. In a container run as its own user, pid 1 is this user's. */
function pid1IsForeign(): boolean {
  const uid = Number(Bun.spawnSync(["ps", "-o", "uid=", "-p", "1"]).stdout.toString().trim());
  return Number.isInteger(uid) && uid !== process.getuid?.();
}
