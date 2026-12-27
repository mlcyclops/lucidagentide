// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/tui_cache_bytes.test.ts - P-TUI.1 Addendum 1 (KV cache in `lucid tui`).
// C1: the gated terminal loads the same cache overlay file the GUI master's ompConfigs loads
//     (harness/omp/acp_config.yml), so providers.anthropic.cacheKeepalive and compaction.idleEnabled are false
//     after omp merges every --config file in order.
// C3: no per-launch bytes in the appended policy or the overlays: two launches in different working folders and
//     session environments hand omp byte-identical --append-system-prompt text and --config file contents.

import { describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { assets, runTui, type RunTuiOpts, type SpawnFn } from "./lucid_acp.ts";
import { NoopBackend, type BackendResolution } from "../runs/sandbox_exec.ts";
import { ompHeadLength } from "../../desktop/omp_bin.ts";

const NOOP_SANDBOX: BackendResolution = { ok: true, backend: new NoopBackend(), disclosed: true };
// The engine path is not what these tests are about; LUCID_TUI_ENGINE=0 keeps them hermetic.
const BASE_ENV = { LUCID_TUI_ENGINE: "0" };

/** The omp argv one runTui launch builds. */
async function launchArgv(cwd: string, env: Record<string, string>, attach?: RunTuiOpts["attach"]): Promise<string[]> {
  let argv: string[] = [];
  const fn: SpawnFn = (_cmd, args) => {
    argv = args.slice(ompHeadLength(["omp", ...args]) - 1);
    return { on(ev: string, cb: (a: unknown) => void) { if (ev === "exit") queueMicrotask(() => cb(0)); } };
  };
  expect(await runTui({ scannerProbe: async () => ({ ok: true }), spawnFn: fn, cwd, env: { ...BASE_ENV, ...env }, sandbox: NOOP_SANDBOX, stderr: () => {}, ...(attach ? { attach } : {}) })).toBe(0);
  return argv;
}
function flagValues(argv: string[], flag: string): string[] {
  const out: string[] = [];
  for (let i = 0; i < argv.length - 1; i++) if (argv[i] === flag) out.push(argv[i + 1]!);
  return out;
}
/** omp deep-merges later --config files over earlier ones. */
function merge(into: Record<string, unknown>, from: Record<string, unknown>): Record<string, unknown> {
  for (const [k, v] of Object.entries(from)) {
    const cur = into[k];
    into[k] = v && typeof v === "object" && !Array.isArray(v) && cur && typeof cur === "object" ? merge({ ...(cur as Record<string, unknown>) }, v as Record<string, unknown>) : v;
  }
  return into;
}

describe("C1 (Ruling 3): lucid tui carries the cache settings from cache_config.yml and nothing else", () => {
  test("cache_config.yml is on the tui argv, acp_config.yml and lucid_tui_session.yml are not, and the merged cache keys are off", async () => {
    const argv = await launchArgv(process.cwd(), {});
    const configs = flagValues(argv, "--config").map((c) => realpathSync(c));
    const omp = realpathSync(join(assets().repo, "harness", "omp"));
    expect(configs).toContain(join(omp, "cache_config.yml"));
    expect(configs).not.toContain(realpathSync(assets().acpConfig));
    expect(configs.some((c) => c.endsWith("lucid_tui_session.yml"))).toBe(false);
    const merged = configs.reduce<Record<string, unknown>>((m, f) => merge(m, (Bun.YAML.parse(readFileSync(f, "utf8")) ?? {}) as Record<string, unknown>), {});
    const anthropic = (merged.providers as Record<string, Record<string, unknown>> | undefined)?.anthropic;
    expect(anthropic?.cacheKeepalive).toBe(false);
    expect((merged.compaction as Record<string, unknown> | undefined)?.idleEnabled).toBe(false);
  });

  test("an unattached lucid tui gets no approval, tools.commands, edit.mode, task.isolation or ask setting from any --config", async () => {
    const argv = await launchArgv(process.cwd(), {});
    for (const f of flagValues(argv, "--config").filter((c) => !c.endsWith("session_config.yml"))) { // every session's sub-agent settings (ADR-0853)
      const y = (Bun.YAML.parse(readFileSync(f, "utf8")) ?? {}) as Record<string, Record<string, unknown> | undefined>;
      expect(y.tools?.approval, `${f}: tools.approval`).toBeUndefined();
      expect(y.tools?.commands, `${f}: tools.commands`).toBeUndefined();
      expect(y.edit?.mode, `${f}: edit.mode`).toBeUndefined();
      expect((y.task?.isolation as unknown), `${f}: task.isolation`).toBeUndefined();
      expect(y.ask, `${f}: ask`).toBeUndefined();
      expect(Object.keys(y).some((k) => /approv/i.test(k)), `${f}: top-level approval key`).toBe(false);
    }
  });
});

describe("Ruling 4: an attached TUI that loads the browser extension gets the GUI's browser approval prompts", () => {
  // The browser_* approval keys acp_config.yml set before Ruling 4 (base 0708ccb58: browser_open is the one gated,
  // exec-tier browser tool, harness/omp/browser_extension.ts:15-20; the iterate tools are read-tier and unprompted).
  const BROWSER_APPROVALS = ["browser_open"];
  const loaded = (argv: string[]): string[] => (argv[argv.indexOf("--lucid-extensions") + 1] ?? "").split(",");
  /** An engine attach whose session loads `extra` (extension names), without a real engine. */
  const fakeAttach = (extra: string[]): RunTuiOpts["attach"] => (async () => ({
    env: {}, session: { protects: ["mcp_result_gate"], convenience: extra }, notices: [], secretNotice: null, detach: async () => {},
  })) as unknown as RunTuiOpts["attach"];
  const mergedSettings = (argv: string[]) => flagValues(argv, "--config").reduce<Record<string, unknown>>((m, f) => merge(m, (Bun.YAML.parse(readFileSync(f, "utf8")) ?? {}) as Record<string, unknown>), {});
  const approvals = (argv: string[]) => ((mergedSettings(argv).tools as Record<string, unknown> | undefined)?.approval ?? {}) as Record<string, unknown>;

  test("with browser_extension.ts on the argv, every browser approval the GUI has is prompt", async () => {
    const argv = await launchArgv(process.cwd(), { LUCID_TUI_ENGINE: "1" }, fakeAttach(["browser_extension"]));
    expect(loaded(argv)).toContain("browser_extension");
    const got = approvals(argv);
    for (const k of BROWSER_APPROVALS) expect(got[k], `tools.approval.${k}`).toBe("prompt");
    // only browser keys: the non-browser approvals stay off the TUI
    for (const k of Object.keys(got)) expect(k.startsWith("browser_"), `non-browser approval ${k}`).toBe(true);
  });

  test("without browser_extension.ts the attached argv has no approval keys", async () => {
    const argv = await launchArgv(process.cwd(), { LUCID_TUI_ENGINE: "1" }, fakeAttach(["knowledge_extension"]));
    expect(loaded(argv)).not.toContain("browser_extension");
    expect(Object.keys(approvals(argv))).toEqual([]);
  });
});

describe("C3: no per-launch bytes in the appended policy or the overlays", () => {
  test("two launches in different folders and session envs give identical policy and overlay bytes", async () => {
    const a = mkdtempSync(join(tmpdir(), "lucid-tui-cache-a-"));
    const b = mkdtempSync(join(tmpdir(), "lucid-tui-cache-b-"));
    try {
      const one = await launchArgv(a, { LUCID_WORKSPACE: a, PI_SESSION_ID: "sess-one", LUCID_AGENT_NAME: "alpha", TZ: "UTC" });
      const two = await launchArgv(b, { LUCID_WORKSPACE: b, PI_SESSION_ID: "sess-two", LUCID_AGENT_NAME: "beta", TZ: "Asia/Tokyo" });
      const policyOne = flagValues(one, "--append-system-prompt");
      expect(policyOne.length).toBe(1);
      expect(flagValues(two, "--append-system-prompt")).toEqual(policyOne);
      for (const s of [a, b, "sess-one", "sess-two", "alpha", "beta"]) expect(policyOne[0]!.includes(s)).toBe(false);
      const bytes = (argv: string[]) => flagValues(argv, "--config").map((f) => readFileSync(f, "utf8"));
      expect(bytes(one).length).toBeGreaterThan(0);
      expect(bytes(two)).toEqual(bytes(one));
    } finally {
      rmSync(a, { recursive: true, force: true });
      rmSync(b, { recursive: true, force: true });
    }
  });
});
