// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/native_session.test.ts - the parts of a session (native_session.ts), the models of a managed one
// (managed_models.ts) and the user's own dotenv files (dotenv_read.ts). The real omp: native/crates/lucid-models/tests/omp_real.rs.

import { afterEach, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseEnv } from "node:util";
import { markLoaded } from "./loaded_marks.ts";
import { keepToPermitted, readRule, refusal, registeredAt } from "./managed_models.ts";
import { loadParts, PARTS } from "./native_session.ts";
import { chatSession } from "../launcher/omp_start.ts";

afterEach(() => { delete (globalThis as Record<symbol, unknown>)[Symbol.for("lucid.native.permittedModels")]; });

type Register = (pi: { on(event: string, handler: string): void; registerTool(tool: string): void; send(text: string): void }) => unknown;
const LIMITS = { files: 1000, part: 100, parts: 250 };
async function load(parts: Record<string, Register>, needed: string[] = []): Promise<{ problem: string | null; out: string[]; got: string[] }> {
  const got: string[] = [];
  const pi = { events: {}, on: (e: string, h: string) => got.push(`${e}:${h}`), registerTool: (t: string) => got.push(t), send: (t: string) => got.push(t) };
  const all: Record<string, Register> = { security_extension: (p) => { p.on("tool_call", "gate"); markLoaded(p, "security_extension"); }, ...parts };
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

test("every part of a chat can be loaded", () => {
  const { protects, convenience } = chatSession({ codeGraph: true });
  expect([...protects, ...convenience].filter((name) => !Object.hasOwn(PARTS, name))).toEqual([]);
});

test("a needed part that is late refuses the session, and all parts together have a limit", async () => {
  const never = (): Promise<never> => new Promise(() => {});
  expect((await load({ late: never }, ["late"])).problem).toBe("late.ts did not load (it did not finish in time)");
  const t = performance.now();
  const seen = await load({ a: never, b: never, c: never, d: never, e: never });
  expect(performance.now() - t).toBeLessThan(250 + 250 + 200);
  expect(seen.out).toHaveLength(5);
});

test("a part that protects the session and swallows its own error is not taken for loaded", async () => {
  const broken: Register = (pi) => { try { pi.on("tool_call", "half"); throw new Error("broken"); } catch { /* not marked, as commit_gate_extension.ts does */ } };
  expect((await load({ commit_gate_extension: broken }, ["commit_gate_extension"])).problem).toBe("commit_gate_extension.ts did not load (it did not register)");
  const left = await load({ commit_gate_extension: broken });
  expect(left).toEqual({ problem: null, out: ["commit_gate_extension: it did not register"], got: ["tool_call:gate"] });
  const idle = await load({ vault_redact_extension: (pi) => markLoaded(pi, "vault_redact_extension") }, ["vault_redact_extension"]);
  expect(idle.problem).toBeNull(); // marked with nothing to do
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
  for (const [path, fits] of [["", true], ["//", true], ["/", true], ["/sub/x", true], ["/../v2", false], ["/../../other/v1", false], ["/%2e%2e/v2", false], ["/./../v2", false], ["/..\\v2", false],
    ["/..%2fv2", false], ["/%252e%252e/v2", false], ["/\t../v2", false], ["?x=/", false], ["/a?x=1", false], ["#/", false], ["/a#b", false], ["@h.example/", false]] as const) {
    expect([path, refusal(r, { ...local, baseUrl: `http://127.0.0.1:1/v1${path}` }) === null]).toEqual([path, fits]);
  }
  expect(refusal(r, { ...local, baseUrl: "http://127.0.0.1:1/v1", remoteCompaction: { endpoint: "http://127.0.0.1:1/v1/../v2" } })).toContain("the address");
  // As the host wrote it, also when a parser would write it another way.
  const asWritten = readRule(rule(["local/m"], { local: "HTTP://LocalHost:80/v1" }))!;
  expect(refusal(asWritten, { ...local, baseUrl: "HTTP://LocalHost:80/v1/" })).toBeNull();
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

/** What omp's packages read from ~/.env with this text, or from one of omp's two files, in a process with these variables. */
function read(text: string, env: Record<string, string> = {}, omps = false): Record<string, string> {
  const code = `const { dotenvFor } = await import(${JSON.stringify(`${import.meta.dir}/dotenv_read.ts`)}); process.stdout.write(dotenvFor(await Bun.stdin.text(), ${omps}));`;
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

/** Windows has one variable for both spellings. */
const SMALL = process.platform === "win32" ? [] : ["http_proxy", "https_proxy", "all_proxy", "no_proxy"];
const USERS = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", ...SMALL, "PI_PROXY", "OMP_PROXY", "PI_PROXY_ANTHROPIC", "PUPPETEER_PROXY", "NODE_EXTRA_CA_CERTS", "SSL_CERT_FILE", "SSL_CERT_DIR", "CLAUDE_CODE_CLIENT_CERT", "CLAUDE_CODE_CLIENT_KEY"];
const OTEL = ["OTEL_EXPORTER_OTLP_ENDPOINT", "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT"];
const SHELL = ["NODE_TLS_REJECT_UNAUTHORIZED", "NODE_OPTIONS", "SSLKEYLOGFILE", "LD_PRELOAD", "LD_LIBRARY_PATH", "LD_AUDIT", "DYLD_INSERT_LIBRARIES", "DYLD_LIBRARY_PATH"];
const lines = (names: string[]): string => names.map((n) => `${n}=/x\n`).join("");

test("which of the user's files a name counts from", () => {
  const text = lines(["MINE", ...USERS, ...OTEL, ...SHELL]);
  const from = (env: Record<string, string>, omps: boolean): string[] => Object.keys(read(text, env, omps)).sort();
  expect(from({}, false)).toEqual(["MINE", ...USERS, ...OTEL].sort());
  expect(from({}, true)).toEqual(["MINE"]);
  expect(from({ LUCID_PERMITTED_MODELS: "{}" }, false)).toEqual(["MINE", ...USERS].sort());
  expect(from({ LUCID_PERMITTED_MODELS: "{}" }, true)).toEqual(["MINE"]);
  expect(from({ LUCID_ENV_ONLY: ["MINE", "HTTP_PROXY", "LD_PRELOAD"].join() }, false)).toEqual(["HTTP_PROXY", "MINE"]);
});

test("a name that is left out is told once, with its file and without its value", () => {
  const home = realpathSync(mkdtempSync(join(tmpdir(), "native-session-")));
  try {
    mkdirSync(join(home, ".omp", "agent"), { recursive: true });
    const files = [join(home, ".env"), join(home, ".omp", ".env"), join(home, ".omp", "agent", ".env")];
    for (const file of files) writeFileSync(file, "MINE=1\nHTTPS_PROXY=http://secret.example\nHTTP_PROXY=http://secret.example\nLD_PRELOAD=/x\nLUCID_X=1\n");
    // Two copies of omp's package read the files.
    const pkg = JSON.stringify(Bun.resolveSync("@oh-my-pi/pi-utils", import.meta.dir));
    const code = `await import(${pkg}); await import(${pkg} + "?again"); console.log([process.env.MINE, process.env.HTTPS_PROXY, process.env.HTTP_PROXY, process.env.LD_PRELOAD].join());`;
    const run = (env: Record<string, string>): { out: string; told: unknown[]; err: string } => {
      const p = Bun.spawnSync([process.execPath, "--no-env-file", "--preload", join(import.meta.dir, "dotenv_read.ts"), "-e", code], { cwd: home, env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, HOME: home, USERPROFILE: home, ...env } });
      const err = p.stderr.toString(), start = "[LUCID] env ";
      return { out: p.stdout.toString().trim(), told: err.split("\n").filter((l) => l.startsWith(start)).map((l) => JSON.parse(l.slice(start.length))), err };
    };
    // HTTP_PROXY has a value of its own, so the files do not matter for it.
    const seen = run({ HTTP_PROXY: "http://mine.example" });
    expect(seen.out).toBe("1,http://secret.example,http://mine.example,");
    expect(seen.told).toEqual([{ file: files[0], names: ["LD_PRELOAD"] }, { file: files[1], names: ["HTTPS_PROXY", "LD_PRELOAD"] }, { file: files[2], names: ["HTTPS_PROXY", "LD_PRELOAD"] }]);
    expect(seen.err).not.toContain("secret.example");
    // What omp starts of itself says nothing, nor is a name told that the user did not ask for.
    expect(run({ LUCID_OMP_BUN: "x" }).told).toEqual([]);
    expect(run({ LUCID_ENV_ONLY: "MINE,HTTPS_PROXY" }).told).toEqual([{ file: files[1], names: ["HTTPS_PROXY"] }, { file: files[2], names: ["HTTPS_PROXY"] }]);
  } finally { rmSync(home, { recursive: true, force: true }); }
});
