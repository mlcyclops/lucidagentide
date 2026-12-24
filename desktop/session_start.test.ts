// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/session_start.test.ts - which stderr lines open a session, without omp. The same rules with the real omp are
// in session_start_live.test.ts.

import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { partsGiven, START_ENV, STARTED } from "../harness/omp/loaded_marks.ts";
import { protectionRefusal, refusalIn, REPAIR } from "../harness/omp/protection_refusal.ts";
import { ACPClient } from "./acp.ts";
import { SessionStart } from "./session_start.ts";

const PARTS = ["security_extension", "mcp_result_gate"];
const make = () => new SessionStart(PARTS);
const line = (s: SessionStart, over: Record<string, unknown> = {}): string => `${STARTED}${JSON.stringify({ start: s.env[START_ENV], session: "s1", parts: PARTS, ...over })}\n`;
const soon = (): number => Date.now() + 40;

describe("SessionStart", () => {
  test("a line with the value, the session and every part opens that session, once", async () => {
    const s = make();
    expect(s.isOpen("s1")).toBe(false);
    s.read(line(s));
    expect(await s.confirm("s1", soon())).toBeNull();
    expect(s.isOpen("s1")).toBe(true);
    expect(s.isOpen("s2")).toBe(false);
    s.close("s1");
    expect(await s.confirm("s1", soon())).toContain("session_guard_extension"); // a closed one needs a new line
  });

  test("a line that comes later is waited for", async () => {
    const s = make();
    const opened = s.confirm("s1", Date.now() + 5_000);
    setTimeout(() => s.read(line(s)), 20);
    expect(await opened).toBeNull();
  });

  for (const [name, over, named] of [
    ["another start's value", { start: "0".repeat(64) }, "session_guard_extension"],
    ["another session", { session: "s2" }, "session_guard_extension"],
    ["a missing part", { parts: ["security_extension"] }, "mcp_result_gate"],
    ["no parts", { parts: undefined }, "session_guard_extension"],
  ] as const) {
    test(`${name} does not open it, and the text names the part`, async () => {
      const s = make();
      s.read(line(s, over));
      expect(await s.confirm("s1", soon())).toContain(named);
      expect(s.isOpen("s1")).toBe(false);
    });
  }

  test("a wait that ended with its request takes no line: the next wait for the session gets it", async () => {
    const s = make();
    const request = new AbortController();
    const first = s.confirm("s1", Date.now() + 5_000, request.signal);
    request.abort();
    expect(await first).toContain("session_guard_extension");
    const second = s.confirm("s1", Date.now() + 300);
    s.read(line(s));
    expect(await second).toBeNull();
    expect(s.isOpen("s1")).toBe(true);
    expect(await s.confirm("s2", Date.now() + 5_000, request.signal)).toContain("session_guard_extension"); // ended before it began
  });

  test("an omp with one session: its line is enough, whatever the id", async () => {
    const s = make();
    s.read(line(s, { session: "any" }));
    expect(await s.confirm(null, soon())).toBeNull();
    expect(s.isOpen("any")).toBe(true);
    expect(await make().confirm(null, soon())).toContain("session_guard_extension");
  });

  test("a session omp replaced is found in the folder of the profile in use", async () => {
    const home = mkdtempSync(join(tmpdir(), "lucid-session-start-"));
    const names = ["HOME", "USERPROFILE", "OMP_PROFILE", "PI_PROFILE", "PI_CONFIG_DIR", "PI_CODING_AGENT_DIR"];
    const before = names.map((n) => process.env[n]);
    try {
      for (const n of names) delete process.env[n];
      Object.assign(process.env, { HOME: home, USERPROFILE: home, OMP_PROFILE: "work" });
      const dir = join(home, ".omp", "profiles", "work", "agent");
      mkdirSync(dir, { recursive: true });
      writeFileSync(join(dir, "acp-session-handles.json"), JSON.stringify({ s1: "s2" }));
      const s = make();
      s.read(line(s, { session: "s2" }));
      expect(await s.confirm("s1", soon())).toBeNull();
      expect(s.isOpen("s1")).toBe(true);
    } finally {
      names.forEach((n, i) => { if (before[i] === undefined) delete process.env[n]; else process.env[n] = before[i]; });
      rmSync(home, { recursive: true, force: true });
    }
  });

  test("nobody waits for an omp that has ended", async () => {
    const s = make();
    const began = Date.now(), waiting = s.confirm("s1", began + 10_000);
    s.end();
    expect(await waiting).toContain("session_guard_extension");
    expect(Date.now() - began).toBeLessThan(5_000);
  });

  test("the line is taken out of the text whole, however the pieces are cut", async () => {
    for (let cut = 1; cut < 60; cut++) {
      const s = make();
      const text = `before\n${line(s)}after [LUCID] started x\n[LUCID] parts {}\n`;
      const out = s.read(text.slice(0, cut)) + s.read(text.slice(cut));
      expect(out).toBe("before\nafter [LUCID] started x\n[LUCID] parts {}\n");
      expect(await s.confirm("s1", soon())).toBeNull();
    }
  });

  test("a line longer than one of the guard's opens nothing, whole or in pieces", async () => {
    for (const cut of [20_000, 100]) {
      const s = make(), text = line(s, { more: "x".repeat(20_000) });
      expect(s.read(text.slice(0, cut)) + s.read(text.slice(cut))).toBe("");
      expect(await s.confirm("s1", soon())).toContain("(session_guard_extension)");
    }
  });

  test("the texts: silence asks to try again first, a file name shows no control characters, no names still make a sentence", () => {
    const silent = protectionRefusal(["session_guard_extension"], "silent");
    expect(silent.indexOf("Try again")).toBeLessThan(silent.indexOf(REPAIR));
    expect(refusalIn(`Error: ${silent} more`)).toBe(silent);
    expect(protectionRefusal(["a\u001b[31m\u202eb.ts"], "foreign")).toContain(": a?[31m?b. ");
    expect(protectionRefusal([])).toBe(`LUCID did not start this session: a part that protects it did not load. ${REPAIR}`);
  });

  test("each start has a value of its own", () => {
    expect(make().env[START_ENV]).toMatch(/^[0-9a-f]{64}$/);
    expect(make().env[START_ENV]).not.toBe(make().env[START_ENV]);
  });

  test("omp's arguments name the parts, on every platform and in every form", () => {
    expect(partsGiven(["acp", "-e", "/r/security_extension.ts", "--trusted-extension=C:\\r\\vault_redact_extension.ts", "--config", "mcp_result_gate.ts"])).toEqual(["security_extension", "vault_redact_extension"]);
    expect(SessionStart.of(["acp", "-e", "x.ts"])).toBeNull();
    expect(SessionStart.of(["acp", "-e", "/r/vault_redact_extension.ts"])?.needed).toEqual(["security_extension", "vault_redact_extension"]);
  });
});

describe("ACPClient", () => {
  /** A stand-in agent: `report` is what it writes to stderr before it answers session/new or session/load. */
  const agent = (report: string, starts?: SessionStart): ACPClient => new ACPClient(process.execPath, ["-e", `
    const start = process.env.${START_ENV};
    const say = (session, parts, value = start) => process.stderr.write("\\n${STARTED}" + JSON.stringify({ start: value, session, parts }) + "\\n");
    const PARTS = ["security_extension"];
    let sessions = 0;
    for await (const l of console) {
      const m = JSON.parse(l);
      const id = m.params?.sessionId ?? "s" + ++sessions;
      if (/new|load/.test(m.method)) { ${report} }
      console.log(JSON.stringify({ jsonrpc: "2.0", id: m.id, result: { sessionId: id, saw: m.method } }));
    }`, "--trusted-extension", "/r/security_extension.ts"], process.cwd(), {}, starts ? { starts } : {});
  const ask = (c: ACPClient, method: string, sessionId?: string) => c.request<{ sessionId: string; saw: string }>(method, { sessionId, prompt: [] }, { timeoutMs: 10_000 });

  test("a session gets its prompt after its report; one that is not open gets none", async () => {
    const c = agent("say(id, PARTS)");
    const err: string[] = [];
    c.onStderr = (t) => { err.push(t); };
    c.start();
    await expect(ask(c, "session/prompt", "s1")).rejects.toThrow("does not have this session open");
    expect((await ask(c, "session/new")).sessionId).toBe("s1");
    expect((await ask(c, "session/prompt", "s1")).saw).toBe("session/prompt");
    expect((await ask(c, "session/load", "old")).saw).toBe("session/load");
    expect((await ask(c, "session/prompt", "old")).saw).toBe("session/prompt");
    await ask(c, "session/close", "old");
    await expect(ask(c, "session/prompt", "old")).rejects.toThrow("does not have this session open");
    expect(err.join("")).not.toContain("started");
    await c.stop();
  });

  test("a report without a part ends the agent, and every later request gives the reason", async () => {
    const c = agent("say(id, [])");
    c.start();
    await expect(ask(c, "session/new")).rejects.toThrow("(security_extension)");
    expect(c.isDead).toBe(true);
    await expect(ask(c, "session/prompt", "s1")).rejects.toThrow("(security_extension)");
  });

  test("omp's own refusal ends the agent too", async () => {
    const c = agent(`console.log(JSON.stringify({ jsonrpc: "2.0", id: m.id, error: { code: -32603, message: "Internal error", data: { details: "Trusted extension failed to load: " + ${JSON.stringify(protectionRefusal(["mcp_result_gate"]))} } } })); continue;`);
    c.start();
    await expect(ask(c, "session/new")).rejects.toThrow(protectionRefusal(["mcp_result_gate"]));
    expect(c.isDead).toBe(true);
  });

  test("an ordinary failure to open a session leaves the agent as it is", async () => {
    const c = agent('if (id === "gone") { console.log(JSON.stringify({ jsonrpc: "2.0", id: m.id, error: { code: -32002, message: "Session not found" } })); continue; } say(id, PARTS)');
    c.start();
    await expect(ask(c, "session/load", "gone")).rejects.toThrow("Session not found");
    expect((await ask(c, "session/new")).sessionId).toBe("s1");
    await c.stop();
  });

  test("a load that fails takes its wait with it: the same load again gets its own report and opens", async () => {
    const c = agent('if (m.method === "session/load" && !globalThis.failed) { globalThis.failed = true; console.log(JSON.stringify({ jsonrpc: "2.0", id: m.id, error: { code: -32002, message: "Session not found" } })); continue; } say(id, PARTS)');
    c.start();
    await expect(ask(c, "session/load", "old")).rejects.toThrow("Session not found");
    expect(c.hasStarted("old")).toBe(false);
    expect((await ask(c, "session/load", "old")).saw).toBe("session/load");
    expect((await ask(c, "session/prompt", "old")).saw).toBe("session/prompt");
    expect(c.isDead).toBe(false);
    await c.stop();
  }, 45_000);

  test("no report, and no answer at all, within the limit: the text names the start check", async () => {
    const answers = [agent(""), agent("continue;")].map(async (c) => {
      c.start();
      const said = await c.request("session/new", {}, { timeoutMs: 30_000 }).then(() => "opened", (e: Error) => e.message); // side by side
      expect({ said, ended: c.isDead }).toEqual({ said: protectionRefusal(["session_guard_extension"], "silent"), ended: true });
    });
    await Promise.all(answers);
  }, 55_000);

  test("the second session needs a report of its own", async () => {
    // What the agent wrote arrives here piece by piece, and the agent says on stderr what it got and that it answered.
    const starts = new SessionStart(["security_extension"]);
    const pieces: string[] = [];
    const read = starts.read.bind(starts);
    starts.read = (chunk) => { pieces.push(chunk.replaceAll(starts.env[START_ENV]!, "<value>")); return read(chunk); };
    const c = agent('process.stderr.write("got " + m.method + " " + id + "\\n"); if (sessions === 1) say(id, PARTS); else say(id, []); setTimeout(() => process.stderr.write("answered " + id + "\\n"), 0);', starts);
    c.start();
    // A step without an answer fails by its name (a real clock: the agent is a real process).
    const step = <T>(name: string, p: Promise<T>): Promise<T> => {
      const late = Promise.withResolvers<never>();
      const timer = setTimeout(() => late.reject(new Error(`${name}: no answer in 12 s`)), 12_000);
      return Promise.race([p, late.promise]).finally(() => clearTimeout(timer));
    };
    await step("first session", ask(c, "session/new"));
    const second = await step("second session", ask(c, "session/new")).then(() => "opened", (e: Error) => e.message);
    if (!second.includes("(security_extension)")) {
      const probe = await step("a prompt for the first", ask(c, "session/prompt", "s1")).then((r) => r.saw, (e: Error) => e.message);
      throw new Error(`${second}; ended=${c.isDead}; second open=${c.hasStarted("s2")}; prompt for the first: ${probe}; pieces=${JSON.stringify(pieces)}`);
    }
    await expect(ask(c, "session/prompt", "s1")).rejects.toThrow("(security_extension)"); // the agent has ended
  }, 40_000);
});
