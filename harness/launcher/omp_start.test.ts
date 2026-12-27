// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/omp_start.test.ts - the one list of an omp session's extensions and settings (P-GATE.2, ADR-0853),
// and the pieces that run inside omp: the loader for convenience extensions and the session guard.

import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, promises as fsPromises, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { loadConvenience, wantedExtensions } from "../omp/convenience_extensions.ts";
import { markLoaded } from "../omp/loaded_marks.ts";
import { protectionRefusal, refusalIn } from "../omp/protection_refusal.ts";
import sessionGuardExtension, { leaveOutCommandModules, trustedNames } from "../omp/session_guard_extension.ts";
import { AGENT_SESSION, chatSession, LANE_SESSION, sessionArgs, SIDE_SESSION, TERMINAL_SESSION } from "./omp_start.ts";

const REPO = join(import.meta.dir, "..", "..");
const KINDS = { chat: chatSession({ codeGraph: true }), lane: LANE_SESSION, side: SIDE_SESSION, terminal: TERMINAL_SESSION };

describe("sessionArgs", () => {
  test("every kind of session: gate first, redaction after the convenience extensions, guard last, session settings last", () => {
    for (const kind of Object.values(KINDS)) {
      const args = sessionArgs({ ...kind, repo: REPO, configs: ["/a.yml"] });
      const names = trustedNames(args);
      expect(names[0]).toBe("security_extension");
      expect(names.at(-1)).toBe("session_guard_extension");
      if (names.includes("vault_redact_extension")) expect(names.indexOf("vault_redact_extension")).toBeGreaterThan(names.indexOf("convenience_extensions"));
      expect(args.slice(-4)).toEqual(["--config", "/a.yml", "--config", join(REPO, "harness", "omp", "session_config.yml")]);
    }
  });

  test("every convenience extension a session names is on disk and in the loader's table", async () => {
    const table = readFileSync(join(REPO, "harness", "omp", "convenience_extensions.ts"), "utf8");
    for (const name of new Set([...Object.values(KINDS).flatMap((k) => k.convenience), "lucid_theme_extension", "lucid_welcome_extension"])) {
      expect(existsSync(join(REPO, "harness", "omp", `${name}.ts`))).toBe(true);
      expect(table).toContain(`${name}: () => import("./${name}.ts")`);
    }
  });

  test("a built agent's tool list is an argument; without one, or with a name that cannot be told apart, it is not started", () => {
    const agent = { ...AGENT_SESSION, repo: REPO };
    expect(sessionArgs({ ...agent, agentTools: ["write", "task"] })).toContain("--lucid-agent-tools=write,task");
    expect(sessionArgs({ ...agent, agentTools: [] })).toContain("--lucid-agent-tools=");
    expect(() => sessionArgs(agent)).toThrow("LUCID did not start this agent");
    expect(() => sessionArgs({ ...agent, agentTools: ["a,b"] })).toThrow("LUCID did not start this agent");
  });

  test("a missing protecting file is a refusal that names it and says how to repair", () => {
    for (const gone of ["security_extension.ts", "commit_gate_extension.ts", "session_guard_extension.ts", "session_config.yml"]) {
      expect(() => sessionArgs({ ...LANE_SESSION, repo: REPO }, (p) => basename(p) !== gone)).toThrow(gone.replace(/\.ts$/, ""));
    }
    expect(protectionRefusal(["a.ts"])).toMatch(/: a\. Reinstall/);
  });
});

describe("refusalIn", () => {
  test("takes LUCID's sentence out of omp's words, and names a file that went away", () => {
    const own = protectionRefusal(["mcp_result_gate"]);
    expect(refusalIn(`Internal error: {"details":"Trusted extension failed to load: Failed to load extension: x; Failed to load extension: ${own}"}`)).toBe(own);
    expect(refusalIn(String.raw`Trusted extension must be an existing module file: C:\Program Files\LUCID\harness\omp\security_extension.ts`)).toBe(protectionRefusal(["security_extension"]));
    const waits = protectionRefusal(["mcp_result_gate", "checkin_extension"], "one of");
    expect(refusalIn(`x\n${waits}\n`)).toBe(waits);
    expect(waits).toContain("did not finish loading: the check of what MCP servers send (mcp_result_gate), the check-in with other agents (checkin_extension). ");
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
});

describe("session_guard_extension", () => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "lucid-guard-")));
  afterAll(() => rmSync(root, { recursive: true, force: true }));

  test("names the protecting extensions that did not register in this session", () => {
    const argv = process.argv;
    const own = (n: string): string[] => ["--trusted-extension", join(REPO, "harness", "omp", `${n}.ts`)];
    try {
      const pi = { events: {}, pi: { getAgentDir: () => join(root, "agent") } };
      process.argv = [...argv, ...own("security_extension"), "--trusted-extension", "/r/mcp_result_gate.ts"];
      expect(() => sessionGuardExtension(pi)).toThrow(protectionRefusal(["mcp_result_gate.ts"], "foreign"));
      process.argv = [...argv, ...own("security_extension"), ...own("mcp_result_gate"), ...own("session_guard_extension")];
      markLoaded(pi, "security_extension");
      expect(() => sessionGuardExtension(pi)).toThrow(protectionRefusal(["mcp_result_gate"]));
      markLoaded(pi, "mcp_result_gate");
      expect(() => sessionGuardExtension(pi)).not.toThrow();
      // A sub-agent of the process: omp goes on without a part, so no tool runs there.
      const denied: unknown[] = [];
      const sub = { ...pi, events: {}, on: (event: string, handler: () => unknown) => { if (event === "tool_call") denied.push(handler()); } };
      sessionGuardExtension(sub as Parameters<typeof sessionGuardExtension>[0]);
      expect(denied).toEqual([{ block: true, reason: protectionRefusal(["security_extension", "mcp_result_gate"]) }]);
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
