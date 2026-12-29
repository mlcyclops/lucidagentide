// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/checkout_gate_route.test.ts - P-OWN.1: the commit gate's route, asked of the real dev.ts by the real hook.
// A verdict that only the gate can give (a command that names more git calls than it weighs) shows that the whole
// command, however long, reached it.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import commitGateExtension from "../harness/omp/commit_gate_extension.ts";
import { GATE_BODY_MAX, GATE_NAMES_MAX } from "./checkout_registry.ts";
import { isolatedHome } from "./scripts/demo_fake_omp.ts";

const root = mkdtempSync(join(tmpdir(), "lucid-gate-route-"));
let engine: Bun.Subprocess | null = null;
let gateUrl = "";
const inherited = { target: process.env.LUCID_INTERJECT_TARGET, url: process.env.LUCID_CHECKOUT_GATE_URL, channel: process.env.LUCID_LANE_CHANNEL };

beforeAll(async () => {
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("LUCID_")));
  const log = join(root, "engine.log"); // a file, not a pipe: nothing has to keep reading it while the tests run
  engine = Bun.spawn([process.execPath, join(import.meta.dir, "dev.ts")], {
    cwd: join(import.meta.dir, ".."),
    env: { ...env, ...isolatedHome(root), LUCID_DATA_ROOT: join(root, "data"), PORT: "0" },
    stdout: Bun.file(log), stderr: "ignore",
  });
  let port: string | undefined;
  for (let i = 0; i < 550 && !port && engine.exitCode === null; i++) {
    await Bun.sleep(100); // real time: waiting on another process, which no fake clock moves
    try { port = /http:\/\/localhost:(\d+)/.exec(readFileSync(log, "utf8"))?.[1]; } catch { /* not written yet */ }
  }
  if (!port) throw new Error("the engine did not come up");
  const origin = `http://127.0.0.1:${port}`;
  const token = /name="lucid-token" content="([0-9a-f]+)"/.exec(await (await fetch(origin)).text())?.[1];
  if (!token) throw new Error("the engine served no token");
  gateUrl = `${origin}/api/checkout/gate?t=${token}`;
  process.env.LUCID_INTERJECT_TARGET = "master";
  process.env.LUCID_CHECKOUT_GATE_URL = gateUrl;
  delete process.env.LUCID_LANE_CHANNEL;
}, 60_000);

afterAll(async () => {
  engine?.kill();
  await engine?.exited;
  for (const [k, v] of [["LUCID_INTERJECT_TARGET", inherited.target], ["LUCID_CHECKOUT_GATE_URL", inherited.url], ["LUCID_LANE_CHANNEL", inherited.channel]] as const) {
    if (v === undefined) delete process.env[k];
    else process.env[k] = v;
  }
  rmSync(root, { recursive: true, force: true, maxRetries: 5 });
});

/** The verdict's reason as the hook hands it to the model, or "allowed". */
async function ask(command: string): Promise<string> {
  let handler: ((event: unknown) => Promise<unknown>) | null = null;
  const pi = { on: (_name: string, h: (event: unknown) => Promise<unknown>) => { handler = h; } };
  commitGateExtension(pi as unknown as Parameters<typeof commitGateExtension>[0]);
  const r = await handler!({ type: "tool_call", toolCallId: "1", toolName: "bash", input: { command } });
  return r && typeof r === "object" && "reason" in r ? String(r.reason) : "allowed";
}

const tooMany = "git add -A;".repeat(GATE_NAMES_MAX + 1);
const script = (chars: number): string => `python3 -c '${"x = [1]\n".repeat(chars / 8)}' && `;

describe("the real gate route", () => {
  test("a command of 17 KB, 200 KB or 700 KB gets the verdict of a short one", async () => {
    const short = await ask(tooMany);
    expect(short).toContain("names too many paths or git calls");
    expect(await ask("git status")).toBe("allowed");
    for (const n of [17_000, 200_000, 700_000]) {
      expect(await ask(`${script(n)}${tooMany}`)).toBe(short);
      expect(await ask(`${script(n)}git status`)).toBe("allowed");
    }
  }, 30_000);

  test("a command over the body limit is refused as too long, with a declared length or without one", async () => {
    expect(await ask(`git status # ${"a".repeat(GATE_BODY_MAX)}`)).toContain("this command is too long for the LUCID engine to check (413)");
    const body = JSON.stringify({ command: `git status # ${"a".repeat(2 * GATE_BODY_MAX)}` });
    const chunked = await fetch(`${gateUrl}&target=master`, { method: "POST", headers: { "content-type": "application/json" }, body: new Blob([body]).stream() });
    expect(chunked.status).toBe(413);
  });

  test("a body that carries no command is refused, not passed over", async () => {
    for (const body of ["{", "{}", "null", JSON.stringify({ command: 7 })]) {
      const res = await fetch(`${gateUrl}&target=master`, { method: "POST", headers: { "content-type": "application/json" }, body });
      expect(await res.json()).toMatchObject({ ok: true, data: { block: true } });
    }
  });

  test("a lane started before the POST route still gets its verdict over GET", async () => {
    const get = async (command: string): Promise<unknown> => (await fetch(`${gateUrl}&target=master&command=${encodeURIComponent(command)}`)).json();
    expect(await get(tooMany)).toMatchObject({ ok: true, data: { block: true } });
    expect(await get("git status")).toMatchObject({ ok: true, data: { block: false } });
  });
});
