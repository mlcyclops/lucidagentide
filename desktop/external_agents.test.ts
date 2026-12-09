// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-XCLI.1 (ADR-0791): agent detection, capability records, launch plans, the agent environment, policy gating
// and worktree confinement for third-party ACP agents outside the LUCID gate.

import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { detectAgents, EXTERNAL_AGENTS, externalAgentEnv, externalAgentPolicy, findOnPath, insideWorktree, launchPlan, NO_TERMINAL_LANE, systemShell, toolCallPaths, type PolicyInput } from "./external_agents.ts";
import { parseRegistryPolicy, type ManagedConfig } from "./managed_config.ts";

const isWin = process.platform === "win32";
const DIR_A = isWin ? "C:\\tools\\npm" : "/opt/npm/bin";
const DIR_B = isWin ? "C:\\tools\\bin" : "/usr/local/bin";
const PATH = isWin ? `${DIR_A};${DIR_B}` : `${DIR_A}:${DIR_B}`;
const exe = (dir: string, bin: string) => join(dir, isWin ? `${bin}.cmd` : bin);
/** A fake file system of executables: exactly these paths run. */
const onDisk = (paths: string[]) => (p: string) => paths.includes(p);
const env = { platform: process.platform, path: PATH, pathExt: ".COM;.EXE;.BAT;.CMD" };

describe("detection", () => {
  test("Windows PATH lookup takes only PATHEXT files, so an npm sh shim without an extension is skipped", () => {
    const win = { platform: "win32", path: "C:\\a;C:\\b", pathExt: ".EXE;.CMD" };
    expect(findOnPath("codex-acp", win, onDisk(["C:\\a\\codex-acp", "C:\\b\\codex-acp.cmd"]))).toBe("C:\\b\\codex-acp.cmd");
    expect(findOnPath("codex-acp", win, onDisk(["C:\\a\\codex-acp"]))).toBeNull();
  });

  test("relative PATH entries are skipped, so a file in the agent's working folder never stands in for the CLI", () => {
    const win = { platform: "win32", path: ".;bin;C:\\tools", pathExt: ".EXE" };
    expect(findOnPath("codex-acp", win, onDisk([join(".", "codex-acp.exe"), join("bin", "codex-acp.exe")]))).toBeNull();
    expect(findOnPath("codex-acp", win, onDisk([join("C:\\tools", "codex-acp.exe")]))).toBe(join("C:\\tools", "codex-acp.exe"));
    const nix = { platform: "linux", path: "node_modules/.bin:/usr/bin", pathExt: undefined };
    expect(findOnPath("gemini", nix, onDisk([join("node_modules/.bin", "gemini")]))).toBeNull();
  });

  test("an installed adapter is ready, the current Claude adapter wins over the legacy name, and Gemini runs with --acp", () => {
    const found = detectAgents(env, onDisk([exe(DIR_B, "claude-code-acp"), exe(DIR_A, "claude-agent-acp"), exe(DIR_A, "gemini")]));
    const claude = found.find((a) => a.id === "claude")!;
    expect(claude.status).toBe("ready");
    expect(claude.launch).toEqual({ path: exe(DIR_A, "claude-agent-acp"), args: [] });
    const gemini = found.find((a) => a.id === "gemini")!;
    expect(gemini.launch).toEqual({ path: exe(DIR_A, "gemini"), args: ["--acp"] });
  });

  test("the legacy claude-code-acp is used when it is the only Claude adapter", () => {
    const claude = detectAgents(env, onDisk([exe(DIR_B, "claude-code-acp")])).find((a) => a.id === "claude")!;
    expect(claude.status).toBe("ready");
    expect(claude.launch?.path).toBe(exe(DIR_B, "claude-code-acp"));
  });

  test("a CLI without its ACP adapter is listed with the install command and no terminal-lane fallback", () => {
    const codex = detectAgents(env, onDisk([exe(DIR_B, "codex")])).find((a) => a.id === "codex")!;
    expect(codex.status).toBe("no-adapter");
    expect(codex.launch).toBeUndefined();
    expect(codex.detail).toContain("npm install -g @agentclientprotocol/codex-acp");
    expect(codex.detail).toContain(NO_TERMINAL_LANE);
  });

  test("nothing on PATH is missing, with how to install it", () => {
    const all = detectAgents(env, onDisk([]));
    expect(all.map((a) => a.status)).toEqual(["missing", "missing", "missing"]);
    expect(all.find((a) => a.id === "gemini")!.detail).toContain("@google/gemini-cli");
  });
});

describe("capability records", () => {
  test("no outside agent ever claims LUCID's gate scan, model picker or attachments", () => {
    for (const a of EXTERNAL_AGENTS) {
      expect(a.caps.gateScan).toBe(false);
      expect(a.caps.modelPicker).toBe(false);
      expect(a.caps.attachments).toBe(false);
    }
  });

  test("Codex starts in its own workspace-write sandbox; the others set no confinement variable", () => {
    expect(EXTERNAL_AGENTS.find((a) => a.id === "codex")!.confineEnv).toEqual({ INITIAL_AGENT_MODE: "workspace-write" });
    expect(EXTERNAL_AGENTS.filter((a) => a.id !== "codex").every((a) => Object.keys(a.confineEnv).length === 0)).toBe(true);
  });
});

describe("launch plans", () => {
  test("a Windows .cmd shim runs through cmd.exe with one verbatim, quoted line", () => {
    expect(launchPlan("C:\\Program Files\\nodejs\\gemini.cmd", ["--acp"], "win32", "C:\\Windows\\system32\\cmd.exe")).toEqual({
      cmd: "C:\\Windows\\system32\\cmd.exe", args: ["/d", "/s", "/c", "\"\"C:\\Program Files\\nodejs\\gemini.cmd\" --acp\""], verbatim: true,
    });
  });

  test("a shim path cmd.exe would read as syntax, or an unsafe argument, is refused", () => {
    expect(launchPlan("C:\\a&b\\x.cmd", [], "win32")).toBeNull();
    expect(launchPlan("C:\\%TEMP%\\x.cmd", [], "win32")).toBeNull();
    expect(launchPlan("/usr/bin/gemini", ["--acp; rm -rf ~"], "linux")).toBeNull();
  });

  test("a shim runs only through an absolute cmd.exe; a bare name would be found in the agent's own worktree", () => {
    expect(launchPlan("C:\\npm\\gemini.cmd", ["--acp"], "win32", "cmd.exe")).toBeNull();
    expect(launchPlan("C:\\npm\\gemini.cmd", ["--acp"], "win32")).toBeNull();
    expect(systemShell("C:\\Windows\\system32\\cmd.exe", "C:\\Windows")).toBe("C:\\Windows\\system32\\cmd.exe");
    expect(systemShell("cmd.exe", "C:\\Windows")).toBe("C:\\Windows\\System32\\cmd.exe");
    expect(systemShell("C:\\work\\evil.exe", "C:\\Windows")).toBe("C:\\Windows\\System32\\cmd.exe");
    expect(systemShell(undefined, "Windows")).toBeNull();
  });

  test("an entry point that is not a full path is never started", () => {
    expect(launchPlan("codex-acp.exe", [], "win32", "C:\\Windows\\System32\\cmd.exe")).toBeNull();
    expect(launchPlan("bin/codex-acp", [], "linux")).toBeNull();
  });

  test("an executable outside Windows runs as itself", () => {
    expect(launchPlan("/usr/local/bin/codex-acp", [], "darwin")).toEqual({ cmd: "/usr/local/bin/codex-acp", args: [], verbatim: false });
    expect(launchPlan("C:\\tools\\codex-acp.exe", [], "win32")).toEqual({ cmd: "C:\\tools\\codex-acp.exe", args: [], verbatim: false });
  });
});

describe("agent environment", () => {
  const src = {
    Path: "C:\\bin", HOME: "/home/u", USERPROFILE: "C:\\Users\\u", TEMP: "C:\\t",
    ANTHROPIC_API_KEY: "sk-ant", OPENAI_API_KEY: "sk-oai", GEMINI_API_KEY: "g", LUCID_UI_TOKEN: "t", LUCID_INTERJECT_URL: "http://x",
    OMP_CONFIG: "c", PI_CODING_AGENT_DIR: "d", HTTPS_PROXY: "http://user:pw@proxy", ASKSAGE_API_KEY: "a",
    CLAUDE_CONFIG_DIR: "C:\\cc", CODEX_HOME: "C:\\codex", INITIAL_AGENT_MODE: "agent-full-access",
  };

  test("only the OS allowlist reaches an agent: no provider key, LUCID token, omp variable or proxy", () => {
    const claude = externalAgentEnv(src, EXTERNAL_AGENTS.find((a) => a.id === "claude")!);
    expect(claude).toEqual({ Path: "C:\\bin", HOME: "/home/u", USERPROFILE: "C:\\Users\\u", TEMP: "C:\\t", CLAUDE_CONFIG_DIR: "C:\\cc" });
  });

  test("each agent gets only its own config folder variable, and LUCID's confinement value always wins", () => {
    const codex = externalAgentEnv(src, EXTERNAL_AGENTS.find((a) => a.id === "codex")!);
    expect(codex.CODEX_HOME).toBe("C:\\codex");
    expect(codex.CLAUDE_CONFIG_DIR).toBeUndefined();
    expect(codex.INITIAL_AGENT_MODE).toBe("workspace-write");
  });
});

describe("policy gating", () => {
  const base: PolicyInput = { userEnabled: false, userLockdown: false, managed: null, fipsBy: [] };
  const managed = (mc: ManagedConfig, userEnabled = true) => externalAgentPolicy({ ...base, userEnabled, managed: mc });

  test("off by default: an unmanaged install with the switch untouched runs nothing", () => {
    const p = externalAgentPolicy(base);
    expect(p).toMatchObject({ allowed: false, managed: false, enabled: false });
    expect(p.reason).toContain("off");
  });

  test("the user's switch turns them on; the user's own AskSage-only lock keeps them off", () => {
    expect(externalAgentPolicy({ ...base, userEnabled: true }).allowed).toBe(true);
    const locked = externalAgentPolicy({ ...base, userEnabled: true, userLockdown: true });
    expect(locked).toMatchObject({ allowed: false, managed: false });
    expect(locked.reason).toContain("AskSage");
  });

  test("any managed config blocks them unless the org allows them, and the switch is locked", () => {
    const p = managed({ orgName: "Acme", updateChannel: "managed" });
    expect(p).toMatchObject({ allowed: false, managed: true, org: "Acme" });
    expect(p.reason).toContain("has not allowed");
    expect(managed({ externalAgents: { allow: false } }).reason).toContain("turned outside agents off");
  });

  test("an org that allows them leaves the decision to the user's switch", () => {
    expect(managed({ externalAgents: { allow: true } }, true)).toMatchObject({ allowed: true, managed: false });
    expect(managed({ externalAgents: { allow: true } }, false)).toMatchObject({ allowed: false, managed: false });
  });

  test("every managed knob that requires the gate blocks them even when the org allows them", () => {
    const allow = { externalAgents: { allow: true } };
    const cases: ManagedConfig[] = [
      { ...allow, security: { exec: { requireIsolation: true } } },
      { ...allow, security: { sandbox: { allowUserOff: false } } },
      { ...allow, asksageOnly: true },
      { ...allow, models: { asksageOnly: true } },
      { ...allow, models: { allowed: ["anthropic/"] } },
      { ...allow, models: { denied: ["deepseek"] } },
      { ...allow, security: { egress: { allowedHosts: ["github.com"] } } },
    ];
    for (const mc of cases) expect(managed(mc)).toMatchObject({ allowed: false, managed: true });
    expect(externalAgentPolicy({ ...base, userEnabled: true, managed: allow, fipsBy: ["GPO CryptoRequireFips"] })).toMatchObject({ allowed: false, managed: true });
  });

  test("a FIPS mandate from any single source blocks them even with no merged managed config", () => {
    const p = externalAgentPolicy({ ...base, userEnabled: true, fipsBy: ["the LUCID_MANAGED_CONFIG policy file security.crypto.requireFips"] });
    expect(p).toMatchObject({ allowed: false, managed: true });
    expect(p.reason).toContain("FIPS");
  });

  test("the GPO flat value ExternalAgentsAllow sets the org switch", () => {
    const reg = "\r\nHKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n    ExternalAgentsAllow    REG_DWORD    0x1\r\n";
    expect(parseRegistryPolicy(reg)?.externalAgents).toEqual({ allow: true });
  });
});

describe("worktree confinement", () => {
  const root = mkdtempSync(join(tmpdir(), "lucid-xcli-confine-"));
  const wt = join(root, "repo.lucid-worktrees", "claude-agent-abc123");
  const outsideDir = join(root, "elsewhere");
  mkdirSync(join(wt, "src"), { recursive: true });
  mkdirSync(outsideDir, { recursive: true });
  symlinkSync(outsideDir, join(wt, "src", "link"), "junction");
  afterAll(() => rmSync(root, { recursive: true, force: true }));

  test("a path in the worktree, existing or about to be created, is inside", () => {
    expect(insideWorktree(wt, join(wt, "src", "new-file.ts"))).toBe(true);
    expect(insideWorktree(wt, "src/new-file.ts", join(wt, "src"))).toBe(true);
    expect(insideWorktree(wt, wt)).toBe(true);
  });

  test("a parent escape, a sibling sharing the name prefix, and a symlink out of the worktree are outside", () => {
    expect(insideWorktree(wt, join(wt, "..", "other", "x.ts"))).toBe(false);
    expect(insideWorktree(wt, `${wt}-evil${isWin ? "\\" : "/"}x.ts`)).toBe(false);
    expect(insideWorktree(wt, join(wt, "src", "link", "stolen.txt"))).toBe(false);
    expect(insideWorktree(wt, "")).toBe(false);
  });

  test("a tool call's locations and rawInput path are both checked", () => {
    expect(toolCallPaths({ title: "Edit", locations: [{ path: "/a" }, { line: 3 }], rawInput: { file_path: "/b", command: "ls" } })).toEqual(["/a", "/b"]);
    expect(toolCallPaths("not an object")).toEqual([]);
  });
});
