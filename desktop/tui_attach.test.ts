// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.1: TuiClients binds a client to its pid and that process's start time, knows its clients by registration,
// hands out no beat, grant or git URL, and reports when the last client left.

import { expect, test } from "bun:test";
import { ownPidAlive, TuiClients, type TuiAttachDeps } from "./tui_attach.ts";

function setup(over: Partial<TuiAttachDeps> = {}) {
  const registered = new Map<string, unknown>();
  const procs = new Map<number, string>([[4242, "start-a"]]);
  let empty = 0;
  const deps: TuiAttachDeps = {
    channels: { register: (id, k) => registered.set(id, k), forget: (id) => registered.delete(id) },
    pidAlive: (pid) => procs.has(pid),
    startId: (pid) => procs.get(pid) ?? null,
    engineEnv: () => ({
      LUCID_KB_RETRIEVE_URL: "http://127.0.0.1:1/api/kb/retrieve?t=AGENT",
      LUCID_STREAM_BEAT_URL: "http://127.0.0.1:1/api/agent/beat?t=AGENT",
      LUCID_SANDBOX_GRANT_URL: "http://127.0.0.1:1/api/sandbox/grant?t=AGENT",
      LUCID_GIT_URL: "http://127.0.0.1:1/api/git/exec?t=AGENT",
      LUCID_SOMETHING_ELSE_URL: "http://127.0.0.1:1/x?t=AGENT",
    }),
    endpointFile: () => null,
    capabilities: () => ({ browser: false, secretIntake: false, creator: false, codeGraphAgent: false }),
    audit: () => {},
    onEmpty: () => { empty++; },
    ...over,
  };
  return { tc: new TuiClients(deps), registered, procs, empty: () => empty };
}

test("env: listed vars only, t emptied, no beat / grant / git URL", () => {
  const { tc } = setup();
  const r = tc.attach(4242);
  if ("error" in r) throw new Error(r.error);
  expect(r.env.LUCID_KB_RETRIEVE_URL).toBe("http://127.0.0.1:1/api/kb/retrieve?t=");
  for (const k of ["LUCID_STREAM_BEAT_URL", "LUCID_SANDBOX_GRANT_URL", "LUCID_GIT_URL", "LUCID_SOMETHING_ELSE_URL"]) expect(r.env[k]).toBeUndefined();
  expect(Object.values(r.env).some((v) => v.includes("AGENT"))).toBe(false);
});

test("a reused pid (new start time) ends the client and frees its key", () => {
  const { tc, registered, procs } = setup();
  const r = tc.attach(4242, 0);
  if ("error" in r) throw new Error(r.error);
  expect(tc.alive(r.clientId, 1)).toBe(true);
  procs.set(4242, "start-b");
  expect(tc.alive(r.clientId, 1_000_000)).toBe(false);
  expect(registered.has(r.clientId)).toBe(false);
  expect(tc.isTui(r.clientId)).toBe(false);
});

test("the sweep rereads the start time", () => {
  const { tc, procs } = setup();
  const r = tc.attach(4242, Date.now());
  if ("error" in r) throw new Error(r.error);
  procs.set(4242, "start-b");
  tc.sweep();
  expect(tc.size).toBe(0);
});

test("unreadable start time at attach is refused", () => {
  const { tc } = setup({ startId: () => null });
  expect(tc.attach(4242)).toMatchObject({ status: 409 });
});

test("isTui is by registration, not by the tui- prefix", () => {
  const { tc } = setup();
  expect(tc.isTui("tui-0123456789abcdef")).toBe(false);
});

test("onEmpty fires when the last client leaves, not before", () => {
  const { tc, procs, empty } = setup();
  procs.set(5000, "s5");
  const a = tc.attach(4242);
  const b = tc.attach(5000);
  if ("error" in a || "error" in b) throw new Error("attach");
  tc.detach(a.clientId);
  expect(empty()).toBe(0);
  procs.delete(5000);
  tc.sweep();
  expect(empty()).toBe(1);
});

test("ownPidAlive: own process yes, pid 1 (another user's) no", () => {
  expect(ownPidAlive(process.pid)).toBe(true);
  if (process.platform !== "win32" && process.getuid?.() !== 0) expect(ownPidAlive(1)).toBe(false);
});
