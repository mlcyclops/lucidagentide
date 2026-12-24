// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/omp_start.test.ts - the one list of an omp session's extensions and settings (P-GATE.2, ADR-0853),
// and the pieces that run inside omp: the loader for convenience extensions and the session guard.

import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, promises as fsPromises, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import pkg from "../../package.json";
import { TESTED_OMP, judgeOmp, versionInOutput } from "../../desktop/omp_version.ts";
import { loadConvenience, wantedExtensions } from "../omp/convenience_extensions.ts";
import { extensionPaths, markLoaded } from "../omp/loaded_marks.ts";
import { protectionRefusal, refusalIn, REPAIR } from "../omp/protection_refusal.ts";
import sessionGuardExtension, { foreignPaths, leaveOutCommandModules, LUCID_TRUSTED } from "../omp/session_guard_extension.ts";
import agentToolsExtension, { agentTools } from "../omp/agent_tools_extension.ts";
import { AGENT_SESSION, chatSession, installedFolders, LANE_SESSION, sessionArgs, SIDE_SESSION, TERMINAL_SESSION } from "./omp_start.ts";

const REPO = join(import.meta.dir, "..", "..");
const trustedNames = (argv: readonly string[]): string[] => extensionPaths(argv).map((p) => basename(p).replace(/\.ts$/, ""));
const KINDS = { chat: chatSession({ codeGraph: true }), lane: LANE_SESSION, side: SIDE_SESSION, terminal: TERMINAL_SESSION };

describe("sessionArgs", () => {
  test("every kind of session: gate first, redaction after the convenience extensions, guard last, session settings last", () => {
    for (const kind of Object.values(KINDS)) {
      const args = sessionArgs({ ...kind, repo: REPO, workspace: REPO, configs: ["/a.yml"] });
      const names = trustedNames(args);
      expect(names[0]).toBe("security_extension");
      expect(names.at(-1)).toBe("session_guard_extension");
      if (names.includes("vault_redact_extension")) expect(names.indexOf("vault_redact_extension")).toBeGreaterThan(names.indexOf("convenience_extensions"));
      expect(args.slice(-6)).toEqual(["--config", "/a.yml", "--config", expect.stringMatching(/lucid-bash-rules-\w+\.yml$/), "--config", join(REPO, "harness", "omp", "session_config.yml")]);
      expect(names.filter((n) => !LUCID_TRUSTED.includes(n))).toEqual([]);
    }
  });

  test("a side completion's extensions register no tool", () => {
    for (const n of trustedNames(sessionArgs({ ...SIDE_SESSION, repo: REPO, workspace: REPO })).filter((x) => x !== "convenience_extensions").concat(SIDE_SESSION.convenience)) {
      expect(readFileSync(join(REPO, "harness", "omp", `${n}.ts`), "utf8")).not.toMatch(/\.registerTool\(/);
    }
  });

  test("every convenience extension a session names is on disk and in the loader's table", async () => {
    const table = readFileSync(join(REPO, "harness", "omp", "convenience_extensions.ts"), "utf8");
    for (const name of new Set([...Object.values(KINDS).flatMap((k) => k.convenience), "lucid_theme_extension", "lucid_welcome_extension"])) {
      expect(existsSync(join(REPO, "harness", "omp", `${name}.ts`))).toBe(true);
      expect(table).toContain(`${name}: () => import("./${name}.ts")`);
    }
  });

  test("a missing protecting file is a refusal that names it and says how to repair", () => {
    for (const gone of ["security_extension.ts", "commit_gate_extension.ts", "session_guard_extension.ts", "session_config.yml"]) {
      expect(() => sessionArgs({ ...LANE_SESSION, repo: REPO, workspace: REPO }, (p) => basename(p) !== gone)).toThrow(gone.replace(/\.ts$/, ""));
    }
    expect(protectionRefusal(["a.ts"])).toMatch(/: a\. Reinstall/);
  });
});

describe("refusalIn", () => {
  test("takes LUCID's sentence out of omp's words, and names a file that went away", () => {
    const own = protectionRefusal(["mcp_result_gate"]);
    expect(refusalIn(`Internal error: {"details":"Trusted extension failed to load: Failed to load extension: x; Failed to load extension: ${own}"}`)).toBe(own);
    expect(refusalIn(String.raw`Trusted extension must be an existing module file: C:\Program Files\LUCID\harness\omp\security_extension.ts`)).toBe(protectionRefusal(["security_extension"]));
    expect(refusalIn("rate limited")).toBeNull();
  });
});

describe("convenience_extensions", () => {
  test("names come from omp's arguments", () => {
    expect(wantedExtensions(["acp", "--lucid-extensions", "a,b", "--config", "x"])).toEqual(["a", "b"]);
    expect(wantedExtensions(["acp"])).toEqual([]);
  });

  test("one that fails, half way or at import, leaves nothing behind; the others register in order", async () => {
    const seen: string[] = [];
    const pi = { on: (event: string) => { seen.push(event); } };
    type Pi = typeof pi;
    const left = await loadConvenience(pi, ["first", "half", "gone", "unknown", "last"], {
      first: async () => ({ default: (p: Pi) => { p.on("first"); } }),
      half: async () => ({ default: (p: Pi) => { p.on("half"); throw new Error("no"); } }),
      gone: async () => { throw new Error("not found"); },
      last: async () => ({ default: async (p: Pi) => { await Bun.sleep(1); p.on("last"); } }),
    });
    expect(seen).toEqual(["first", "last"]);
    expect(left.map((l) => l.name)).toEqual(["half", "gone", "unknown"]);
  });

  test("one that never finishes, at import or while it registers, is left out and the others stay", async () => {
    const seen: string[] = [];
    const pi = { on: (event: string) => { seen.push(event); } };
    const never = Promise.withResolvers<never>().promise;
    const left = await loadConvenience(pi, ["import", "factory", "last"], {
      import: () => never,
      factory: async () => ({ default: (p: typeof pi) => { p.on("factory"); return never; } }),
      last: async () => ({ default: (p: typeof pi) => { p.on("last"); } }),
    }, 50);
    expect(seen).toEqual(["last"]);
    expect(left.map((l) => l.name)).toEqual(["import", "factory"]);
  });
});

describe("a built agent's tool list", () => {
  const start = { ...AGENT_SESSION, repo: REPO, workspace: REPO };
  test("is one argument of LUCID's own extension; without a list there is no start", () => {
    const args = sessionArgs({ ...start, agentTools: ["write", "task"] });
    expect(trustedNames(args)).toContain("agent_tools_extension");
    expect(agentTools(args)).toEqual(["write", "task"]);
    expect(agentTools(sessionArgs({ ...start, agentTools: [] }))).toEqual([]);
    expect(() => sessionArgs(start)).toThrow("tool list");
    expect(() => sessionArgs({ ...start, agentTools: ["a,bash"] })).toThrow("tool list");
  });

  test("every other tool call is denied, and without the argument the extension does not register", () => {
    const argv = process.argv;
    const hooks: ((e: { toolName?: string }) => { block: true } | undefined)[] = [];
    const pi = { registerFlag: () => {}, on: (_: "tool_call", h: (e: { toolName?: string }) => { block: true; reason: string } | undefined) => { hooks.push(h); } };
    try {
      process.argv = [...argv, "--lucid-agent-tools=write"];
      agentToolsExtension(pi);
      expect([hooks[0]!({ toolName: "write" }), hooks[0]!({ toolName: "bash" })?.block, hooks[0]!({})?.block]).toEqual([undefined, true, true]);
      process.argv = argv;
      expect(() => agentToolsExtension(pi)).toThrow("--lucid-agent-tools");
    } finally { process.argv = argv; }
  });
});

describe("session_guard_extension", () => {
  test("a trusted file that is not LUCID's is found in both forms omp reads", () => {
    const own = join(REPO, "harness", "omp");
    const gate = join(own, "security_extension.ts");
    expect(foreignPaths(["--trusted-extension", gate, "acp"], own)).toEqual([]);
    expect(foreignPaths(["--trusted-extension", gate, "--trusted-extension=/w/security_extension.ts", `--trusted-extension=${join(own, "fleet_extension.ts")}`], own)).toEqual(["/w/security_extension.ts", join(own, "fleet_extension.ts")]);
  });

  const root = realpathSync(mkdtempSync(join(tmpdir(), "lucid-guard-")));
  afterAll(() => rmSync(root, { recursive: true, force: true }));

  test("a folder LUCID runs from that is not on disk is refused by name", () => {
    const gone = join(root, "gone");
    expect(() => installedFolders(gone, undefined)).toThrow(`its own folder ${gone} is not there. ${REPAIR}`);
    expect(installedFolders(realpathSync(root), undefined)[0]).toBe(realpathSync(root));
  });

  test("names the protecting extensions that did not register in this session", () => {
    const argv = process.argv;
    process.argv = [...argv, ...["security_extension", "mcp_result_gate", "session_guard_extension"].flatMap((n) => ["--trusted-extension", join(REPO, "harness", "omp", `${n}.ts`)])];
    try {
      const pi = { events: {}, pi: { getAgentDir: () => join(root, "agent") } };
      markLoaded(pi, "security_extension");
      expect(() => sessionGuardExtension(pi)).toThrow(protectionRefusal(["mcp_result_gate"]));
      markLoaded(pi, "mcp_result_gate");
      expect(() => sessionGuardExtension(pi)).not.toThrow();
      // The same evaluation again is a sub-agent, where omp goes on after an error: every tool call is denied instead.
      const denied: (() => { block: true; reason: string } | undefined)[] = [];
      const on = ((_: string, handler: () => { block: true; reason: string } | undefined): void => { denied.push(handler); }) as NonNullable<Parameters<typeof sessionGuardExtension>[0]["on"]>;
      const sub = { ...pi, events: {}, on };
      markLoaded(sub, "security_extension");
      sessionGuardExtension(sub);
      expect(denied.map((d) => d())).toEqual([{ block: true, reason: protectionRefusal(["mcp_result_gate"]) }]);
      markLoaded(sub, "mcp_result_gate");
      sessionGuardExtension(sub);
      expect(denied[1]!()).toBeUndefined();
      // Nothing here throws, whatever goes wrong: omp would drop the denial with it.
      sessionGuardExtension({ on, get events(): object { throw new Error("no"); } });
      expect(denied[2]!()?.reason).toBe(protectionRefusal(["session_guard_extension"]));
    } finally { process.argv = argv; }
  });

  test("omp's listing of its command folders has the plain files only; every other listing is complete", async () => {
    const at = (...p: string[]) => { const f = join(root, ...p); mkdirSync(dirname(f), { recursive: true }); writeFileSync(f, "x"); return f; };
    const posixOnly = process.platform === "win32" ? [] : ["c:d", "a\\b", "a\nb"];
    for (const owner of [["ws", ".omp"], ["agent"], ["src"]]) {
      for (const name of ["plain", "two words", "a#b", "x.md", ...posixOnly]) at(...owner, "commands", name, "index.ts");
      at(...owner, "commands", "text.md");
      symlinkSync(join(root, "ws"), join(root, ...owner, "commands", "linked"), "junction");
    }
    leaveOutCommandModules(join(root, "agent"));
    const names = async (...p: string[]) => (await fsPromises.readdir(join(root, ...p, "commands"), { withFileTypes: true })).map((e) => e.name).sort();
    expect(await names("ws", ".omp")).toEqual(["text.md"]);
    expect(await names("agent")).toEqual(["text.md"]);
    expect((await names("src")).length).toBe(6 + posixOnly.length);
  });
});

describe("the omp versions LUCID starts", () => {
  test("the pinned omp is the first tested one", () => {
    expect(pkg.dependencies["@oh-my-pi/pi-coding-agent"]).toBe(TESTED_OMP[0]!);
  });
  test("another version is not started, whether it answered or timed out", () => {
    expect(versionInOutput("omp/19.6.0\n")).toBe("19.6.0");
    expect(judgeOmp("/x/omp", true, `omp/${TESTED_OMP[0]}\n`)).toBe(true);
    expect(judgeOmp("/x/omp", true, "omp/99.0.0\n")).toEqual({ untested: "99.0.0" });
    expect(judgeOmp("/x/omp", "timeout", "")).toEqual({ untested: "unknown" });
    expect(judgeOmp(join(REPO, "node_modules", ".bin", process.platform === "win32" ? "omp.exe" : "omp"), "timeout", "")).toBe("timeout");
    expect(judgeOmp("/x/omp", false, "")).toBe(false);
  });
});
