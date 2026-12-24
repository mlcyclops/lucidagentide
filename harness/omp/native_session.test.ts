// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/native_session.test.ts - the parts of a session (native_session.ts), the models of a managed one
// (managed_models.ts) and the user's own dotenv files (dotenv_read.ts). The real omp: native/crates/lucid-models/tests/omp_real.rs.

import { afterEach, expect, test } from "bun:test";
import { parseEnv } from "node:util";
import { keepToPermitted, readRule, refusal, registeredAt } from "./managed_models.ts";
import { loadParts } from "./native_session.ts";

afterEach(() => { delete (globalThis as Record<symbol, unknown>)[Symbol.for("lucid.native.permittedModels")]; });

type Register = (pi: { on(event: string, handler: string): void; registerTool(tool: string): void; send(text: string): void }) => unknown;
const LIMITS = { files: 1000, part: 100, parts: 250 };
async function load(parts: Record<string, Register>, needed: string[] = []): Promise<{ problem: string | null; out: string[]; got: string[] }> {
  const got: string[] = [];
  const pi = { on: (e: string, h: string) => got.push(`${e}:${h}`), registerTool: (t: string) => got.push(t), send: (t: string) => got.push(t) };
  const all: Record<string, Register> = { security_extension: (p) => p.on("tool_call", "gate"), ...parts };
  const table = Object.fromEntries(Object.entries(all).map(([name, register]) => [name, async () => ({ default: register })]));
  const asked = Object.keys(all).map((name) => ({ name, needed: name === "security_extension" || needed.includes(name) }));
  const { problem, out } = await loadParts(pi, asked, table, LIMITS);
  await Bun.sleep(250); // what is late has come by now
  return { problem, out: out.map((o) => `${o.part}: ${o.why}`), got };
}

test("a part that throws or is late is left out with everything it registered, and the others keep their order", async () => {
  const seen = await load({
    first: (pi) => pi.registerTool("first"),
    half: (pi) => { pi.on("tool_call", "half"); throw new Error("broken"); },
    late: async (pi) => { pi.on("tool_call", "early"); await Bun.sleep(200); pi.on("tool_call", "late"); pi.send("late"); },
    last: async (pi) => { await Bun.sleep(1); pi.registerTool("last"); setTimeout(() => pi.send("later"), 1); },
  });
  expect(seen).toEqual({ problem: null, out: ["half: broken", "late: it did not finish in time"], got: ["tool_call:gate", "first", "last", "later"] });
});

test("a needed part that is late refuses the session, and all parts together have a limit", async () => {
  const never = (): Promise<never> => new Promise(() => {});
  expect((await load({ late: never }, ["late"])).problem).toBe("late.ts did not load (it did not finish in time)");
  const t = performance.now();
  const seen = await load({ a: never, b: never, c: never, d: never, e: never });
  expect(performance.now() - t).toBeLessThan(250 + 250 + 200);
  expect(seen.out).toHaveLength(5);
});

const rule = (models: string[], addresses: Record<string, string> = {}): string => JSON.stringify({ models, addresses });

test("a model is refused unless it is permitted and at an address of LUCID's or of omp's catalog", () => {
  const r = readRule(rule(["anthropic/claude-opus-5-6", "mine/a/b", "local/m"], { local: "http://127.0.0.1:1/v1/" }))!;
  const anthropic = { provider: "anthropic", id: "claude-opus-5-6", baseUrl: "https://api.anthropic.com" };
  expect(refusal(r, anthropic)).toBeNull();
  expect(refusal(r, { ...anthropic, id: "claude-haiku-4-6" })).toContain("not a model");
  expect(refusal(r, { ...anthropic, baseUrl: "https://api.anthropic.com.example" })).toContain("the address");
  expect(refusal(r, { ...anthropic, remoteCompaction: { endpoint: "https://x.example" } })).toContain("the address");
  const local = { provider: "local", id: "m", baseUrl: "http://127.0.0.1:1/v1" };
  expect(refusal(r, local)).toBeNull();
  expect(refusal(r, { ...local, baseUrl: "http://127.0.0.1:1/v10" })).toContain("the address");
  expect(refusal(r, { provider: "mine", id: "a/b", baseUrl: "https://mine.example" })).toContain("the address");
  for (const none of ["", "{}", rule([]), rule(["m"]), '{"models":["a/b"]}']) expect(readRule(none)).toBeNull();
});

test("omp's registry offers and serves permitted models only, also what a part of LUCID registers later", async () => {
  const model = (provider: string, id: string, baseUrl = "https://part.example") => ({ provider, id, baseUrl });
  class Registry {
    getAvailableForProviders() { return [model("part", "a"), model("part", "b"), model("other", "a")]; }
    getAvailable() { return this.getAvailableForProviders(); }
    async getApiKey() { return "key"; }
    async getApiKeyWithCredentialForProvider(_provider: string) { return { apiKey: "key" }; }
    resolver(_target: unknown) { return async () => "key"; }
  }
  expect(keepToPermitted(undefined, rule(["part/a"]))).toContain("not as LUCID knows it");
  expect(keepToPermitted(class {}, rule(["part/a"]))).toContain("not as LUCID knows it");
  expect(keepToPermitted(Registry, "{}")).toContain("could not be read");
  expect(new Registry().getAvailable()).toHaveLength(3);
  expect(keepToPermitted(Registry, rule(["part/a"]))).toBeNull();
  const registry = new Registry() as Registry & { getApiKey(m: object): Promise<string | undefined> };
  expect(registry.getAvailable()).toEqual([]);
  registeredAt("part", "https://part.example/");
  expect(registry.getAvailable()).toEqual([model("part", "a")]);
  expect(await registry.getApiKey(model("part", "a"))).toBe("key");
  expect(await registry.getApiKey(model("other", "a"))).toBeUndefined();
  expect(await registry.resolver(model("part", "a"))()).toBe("key");
  expect(await registry.resolver("part")()).toBe("key");
  for (const no of [model("part", "b"), model("part", "a", "https://x.example"), "other"]) expect(registry.resolver(no)()).rejects.toThrow("LUCID sent nothing");
  expect(await registry.getApiKeyWithCredentialForProvider("other")).toBeUndefined();
});

/** What omp's packages read from a file with this text, in a process with these variables. */
function read(text: string, env: Record<string, string> = {}): Record<string, string> {
  const code = `const { dotenvFor } = await import(${JSON.stringify(`${import.meta.dir}/dotenv_read.ts`)}); process.stdout.write(dotenvFor(await Bun.stdin.text()));`;
  const p = Bun.spawnSync([process.execPath, "--no-env-file", "-e", code], { stdin: Buffer.from(text), env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, ...env } });
  if (!p.success) throw new Error(p.stderr.toString());
  return parseEnv(p.stdout.toString()) as Record<string, string>;
}

test("the user's own files give every variable but those that say what Bun or omp runs", () => {
  const mine = { MY_NAME: "a b # c", ANTHROPIC_API_KEY: "k'1\"2", LINES: "one\ntwo", EMPTY: "", BACK: "a\\nb", PI_SMOL_MODEL: "x/y", OPENAI_BASE_URL: "https://o.example", HTTP_PROXY: "http://p" };
  const own = "MY_NAME='a b # c'\nexport ANTHROPIC_API_KEY=`k'1\"2`\nLINES=\"one\ntwo\"\nEMPTY=\nBACK='a\\nb'\nOMP_SMOL_MODEL=x/y\nPI_SMOL_MODEL=x/y\nOPENAI_BASE_URL=https://o.example\nHTTP_PROXY=http://p\n";
  const taken = ["BUN_OPTIONS", "BUN_INSPECT", "BUN_INSPECT_PRELOAD", "BUN_INSPECT_CONNECT_TO", "PI_CONFIG_FILES", "OMP_CONFIG_FILES", "PI_SHELL_PREFIX", "OMP_SHELL_PREFIX", "CLAUDE_CODE_SHELL_PREFIX", "NULL_PROMPT", "PI_COMPILED", "PI_TEST_RUNTIME", "OMP_NATIVE_LIBRARY_PATH", "NODE_PATH", "BUN_RUNTIME_TRANSPILER_CACHE_PATH", "LUCID_DEV_URL"];
  expect(read(own)).toEqual({ ...mine, OMP_SMOL_MODEL: "x/y" });
  expect(read(own + taken.map((n) => `${n}=/x\nexport ${n}="/y"\n`).join(""))).toEqual({ ...mine, OMP_SMOL_MODEL: "x/y" });
  // A quote that never ends, and a value no quote holds.
  expect(read("A='x\nBUN_OPTIONS=y\nB=z\n").BUN_OPTIONS).toBeUndefined();
  expect(read("BUN_OPTIONS=y\nA=a'b\"c`d\nB=z\n")).toEqual({ B: "z" });
  expect(read(own, { LUCID_PERMITTED_MODELS: "{}" }).OPENAI_BASE_URL).toBeUndefined();
  expect(read(own, { LUCID_ENV_ONLY: "MY_NAME,EMPTY" })).toEqual({ MY_NAME: "a b # c", EMPTY: "" });
});
