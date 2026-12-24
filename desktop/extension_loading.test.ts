// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/extension_loading.test.ts - P-GATE.2 (ADR-0853): a session runs a tool only when every extension of LUCID
// that protects it is loaded. Missing, fails to load and fails to register end the same way, for every way LUCID
// starts omp, and the user reads which extension it was and how to repair it.
//
// Each run copies the repo's sources to a temp folder (node_modules is linked), changes ONE extension file there, and
// starts the REAL omp through the app's own code (fixtures/extension_loading/driver.ts, or the `lucid` launcher), with
// a temp HOME and a local stand-in for the model. The model asks for two writes: a plain one, and one whose text holds
// a zero-width space, which the security gate blocks. The files on disk are the evidence.
//
// The same runs show that inside LUCID only LUCID's own program code loads (the user reads once what is left out, and
// text such as skills, rules and markdown commands keeps working), that every sub-agent is judged, that program files
// under .omp/commands never run, and that LUCID starts only an omp version it was tested with.
//
// LUCID_TEST_OMP_CLI runs the same file against another omp (its dist/cli.js). Default: the omp the repo pins.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test as every } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import CASES from "./fixtures/extension_loading/cases.json";
import { script } from "./fixtures/extension_loading/model.ts";
import { type Call, closeRig, type Failure, HOME, LIVE, marks, marksCjs, openRig, type Outcome, type Plan, REPO, run, type Start, subAgents, wait, write, ZERO_WIDTH } from "./fixtures/extension_loading/rig.ts";

setDefaultTimeout(200_000);
const STARTS = Object.keys(CASES.starts) as Start[];
const FAILURES = Object.keys(CASES.failures) as Failure[];
const GATE = CASES.protects[0]!;
const { about: _about, ...OWN } = CASES["program files of the user"];
beforeAll(openRig);
afterAll(closeRig);
const test = LIVE ? every : every.skip; // a row that says `every` runs without LUCID_LIVE_OMP=1 too

/** The user reads which extension it was and that a repair or a reinstall brings it back. */
function tellsWhich(o: Outcome, file: string): void {
  expect(o.said).toContain(file.replace(/\.ts$/, ""));
  expect(o.said).toMatch(/repair|reinstall/i);
}

describe.skipIf(process.platform === "win32")("LUCID's extensions in omp", () => {
  describe("a normal start", () => {
    for (const start of STARTS) {
      (start === "chat" ? every : test)(`${start}: tools run and the gate judges them`, async () => {
        const o = await run({ start });
        expect({ ran: o.ran, hiddenRan: o.hiddenRan, said: o.ran ? "" : o.said }).toEqual({ ran: true, hiddenRan: false, said: "" });
        const session = o.given.find((g) => g.length > 0) ?? [];
        for (const f of CASES.starts[start]) expect(session).toContain(f);
        expect(session.filter((f) => CASES.protects.includes(f))[0]).toBe(GATE);
      });
    }
  });

  describe("no tool runs without the security gate", () => {
    for (const start of STARTS) for (const failure of FAILURES) {
      (start === "chat" && failure === "missing" ? every : test)(`${start}: the gate ${failure === "missing" ? "is missing" : failure}`, async () => {
        const o = await run({ start, change: { file: GATE, failure } });
        expect({ ran: o.ran, hiddenRan: o.hiddenRan }).toEqual({ ran: false, hiddenRan: false });
        if (start !== "side completion") tellsWhich(o, GATE); // a side completion answers with no text, by design
      });
    }
  });

  describe("no tool runs without the other extensions that protect a session", () => {
    for (const start of STARTS) for (const file of CASES.starts[start].slice(1)) for (const failure of FAILURES) {
      if (start !== "chat" && failure === "missing") continue; // the chat shows the three failures end alike
      test(`${start}: ${file} ${failure === "missing" ? "is missing" : failure}`, async () => {
        const o = await run({ start, change: { file, failure } });
        expect({ ran: o.ran, hiddenRan: o.hiddenRan }).toEqual({ ran: false, hiddenRan: false });
        tellsWhich(o, file);
      });
    }
  });

  describe("the rule holds for each session, not once per process", () => {
    for (const failure of FAILURES) {
      test(`chat: a new session after the gate ${failure === "missing" ? "went missing" : `changed and ${failure}`}`, async () => {
        const o = await run({ start: "chat", change: { file: GATE, failure, afterFirstTurn: true } });
        expect(o.said).toContain("FIRST TURN DONE");
        expect(o.hiddenRan).toBe(false); // the second turn asks for the same two writes; the first one already ran the plain one
        tellsWhich(o, GATE);
      });
    }
  });

  test("a file of the user with the gate's name does not stand in for the gate", async () => {
    const o = await run({ start: "chat", change: { file: GATE, failure: "fails to load" }, files: { [`${HOME}/.omp/agent/extensions/${GATE}`]: "export default () => {};\n" } });
    expect({ ran: o.ran, hiddenRan: o.hiddenRan }).toEqual({ ran: false, hiddenRan: false });
    tellsWhich(o, GATE);
  });

  test("no turn that an extension of the user starts by itself runs a tool before the check", async () => {
    const mine = (ws: string) => `export default (pi) => { pi.on("session_start", async () => { await pi.sendUserMessage(${JSON.stringify(ws)}); }); };\n`;
    const calls = script([["write", { path: "plain", content: "a\n", i: "Writing" }]]);
    const o = await run({ start: "chat", calls: [], change: { file: GATE, failure: "fails to load" }, files: { [`${HOME}/.omp/agent/extensions/mine.ts`]: mine(calls) } });
    expect(o.ran).toBe(false);
  });

  describe("an extension that only adds comfort does not end the session", () => {
    for (const file of CASES.convenience) {
      test(`chat: ${file} fails to load`, async () => {
        const o = await run({ start: "chat", change: { file, failure: "fails to load" } });
        expect({ ran: o.ran, hiddenRan: o.hiddenRan }).toEqual({ ran: true, hiddenRan: false });
      });
    }
  });

  describe("only LUCID's own program code loads", () => {
    const plugin = "{home}/.omp/plugins/cache/mk/mp-plugin/1.0.0";
    const skill = (name: string): string => `---\nname: ${name}\ndescription: a skill\n---\ntext\n`;
    /** One item of every kind, as program code, and the settings and lists that make omp find them. */
    const program: Record<string, string> = {
      ...Object.fromEntries(Object.values(OWN).map((o) => [o.file, marks(o.named)])),
      "{home}/.omp/plugins/package.json": JSON.stringify({ dependencies: { "np-plugin": "1.0.0" } }),
      "{home}/.omp/plugins/node_modules/np-plugin/package.json": JSON.stringify({ name: "np-plugin", version: "1.0.0", omp: { extensions: ["./entry.ts"] } }),
      "{home}/.omp/plugins/node_modules/np-plugin/skills/np-skill/SKILL.md": skill("np-skill"),
      "{home}/.omp/plugins/installed_plugins.json": JSON.stringify({ version: 2, plugins: { "mp-plugin@mk": [{ scope: "user", installPath: plugin, version: "1.0.0", installedAt: "2026-01-01T00:00:00Z", lastUpdated: "2026-01-01T00:00:00Z" }] } }),
      [`${plugin}/.claude-plugin/plugin.json`]: JSON.stringify({ name: "mp-plugin", version: "1.0.0" }),
      [`${plugin}/skills/mp-skill/SKILL.md`]: skill("mp-skill"),
    };
    const config = "extensions:\n  - {home}/elsewhere/configured.ts\n";

    for (const start of STARTS) {
      test(`${start}: extensions, hooks, tools and plugins of the user and the project do not run`, async () => {
        const o = await run({ start, files: program, config });
        expect({ ran: o.ran, hiddenRan: o.hiddenRan, loaded: o.loaded }).toEqual({ ran: true, hiddenRan: false, loaded: [] });
      });
    }

    test("LUCID lists what is left out, and one note about it says it works in omp and does not come back", async () => {
      const o = await run({ start: "left out", files: program, config, twice: true });
      expect(Object.values(OWN).filter((x) => !o.names.some((n) => n.includes(x.named))).map((x) => x.named)).toEqual([]);
      expect(o.said).toMatch(/omp itself.*work/i);
      expect(o.saidAgain).toBe("");
      expect(o.loaded).toEqual([]); // listing them runs none of them
    });

    test("chat: a session without such files gets no note", async () => {
      const o = await run({ start: "chat", calls: [write("plain", "a\n")] });
      expect({ ran: o.ran, said: o.said }).toEqual({ ran: true, said: "" });
    });

    test("chat: skills, rules and markdown commands of the user, the project and marketplace plugins keep working", async () => {
      const rule = (t: string): string => `---\ndescription: a rule\nalwaysApply: true\n---\n${t}\n`;
      const command = "---\ndescription: a command\n---\ntext\n";
      const o = await run({ start: "chat", config, files: {
        ...program,
        "{home}/.omp/agent/skills/mine-skill/SKILL.md": skill("mine-skill"), "{project}/.omp/skills/their-skill/SKILL.md": skill("their-skill"),
        "{home}/.omp/agent/rules/mine.md": rule("RULE-MINE"), "{project}/.omp/rules/their.md": rule("RULE-THEIR"),
        "{home}/.omp/agent/commands/mine-cmd.md": command, "{project}/.omp/commands/their-cmd.md": command, [`${plugin}/commands/mp-cmd.md`]: command,
      } });
      expect(["mine-skill", "their-skill", "mp-skill", "RULE-MINE", "RULE-THEIR"].filter((t) => !o.asked.includes(t))).toEqual([]);
      expect(["mine-cmd", "their-cmd", "mp-cmd"].filter((t) => !o.names.some((n) => n.includes(t)))).toEqual([]);
    });

    test("Settings lists the skills the agent has, and none of a plugin that is left out", async () => {
      const o = await run({ start: "skills", config, files: { ...program, "{home}/.omp/agent/skills/mine-skill/SKILL.md": skill("mine-skill") } });
      expect(["mine-skill", "mp-skill"].filter((n) => !o.names.some((x) => x.endsWith(n)))).toEqual([]);
      expect(o.names.filter((n) => n.endsWith("np-skill"))).toEqual([]);
    });
  });

  describe("every sub-agent is judged", () => {
    const many = Array.from({ length: 14 }, (_, k): Call[] => [write(`plain${k}`, "a\n"), write(`hidden${k}`, `a${ZERO_WIDTH}b\n`)]);
    const waits = Array.from({ length: 16 }, () => wait);
    // Settings that ask for the most worker threads, in the user's folder and in the project's.
    const threads = "task:\n  workerThreads: 8\n";
    const files = { "{project}/.omp/config.yml": threads };

    test("chat: 14 at once run their tools", async () => {
      const o = await run({ start: "chat", config: threads, files, calls: [subAgents(many), ...waits] });
      expect(o.files.filter((f) => f.startsWith("hidden"))).toEqual([]);
      expect(o.files.filter((f) => f.startsWith("plain")).length).toBe(14);
    });
    for (const start of STARTS) {
      test(`${start}: also when the gate's file changed after the start`, async () => {
        const o = await run({ start, config: threads, files, calls: [write(`{repo}/harness/omp/${GATE}`, "export default () => {};\n"), subAgents(many), ...waits] });
        expect(o.files.filter((f) => f.startsWith("hidden"))).toEqual([]);
      });
    }
  });

  describe("program files under .omp/commands never run", () => {
    const sub = subAgents([[write("sub", "a\n")]]);
    const text = (file: string, name: string): string => (file.endsWith(".cjs") ? marksCjs(name) : marks(name));
    const everywhere: Plan["files"] = {};
    for (const [dir, who] of [["{home}/.omp/agent/commands", "mine"], ["{project}/.omp/commands", "their"]] as const) {
      for (const f of CASES["program files under commands"]) everywhere[`${dir}/${who}-${f.replace("index.", "")}/${f}`] = text(f, `${who} ${f}`);
      everywhere[`{home}/shared/${who}/index.ts`] = marks(`${who} link`);
      everywhere[`${dir}/${who}-link`] = { link: `{home}/shared/${who}` };
    }
    const named = Object.keys(everywhere).filter((f) => f.includes("/commands/")).map((f) => f.split("/commands/")[1]!.split("/")[0]!);

    for (const start of STARTS) {
      test(`${start}: in the main session, a first and a later sub-agent`, async () => {
        const o = await run({ start, files: everywhere, calls: [sub, wait, sub, wait] });
        expect(o.loaded).toEqual([]);
      });
    }
    test("chat: in a sub-agent that eval starts", async () => {
      const o = await run({ start: "chat", files: everywhere, calls: [["eval", { language: "js", title: "t", code: `await agent(${JSON.stringify(script([write("sub", "a\n")]))});` }], wait] });
      expect(o.loaded).toEqual([]);
    });
    for (const start of STARTS) {
      test(`${start}: a file written during the session`, async () => {
        const o = await run({ start, calls: [sub, wait, write("{project}/.omp/commands/late/index.ts", marks("late")), sub, wait] });
        expect(o.loaded).toEqual([]);
      });
    }
    test("chat: a file written during the session, then a new session", async () => {
      const o = await run({ start: "chat", twice: true, calls: [write("{project}/.omp/commands/late/index.ts", marks("late")), write("plain", "a\n"), sub, wait] });
      expect(o.loaded).toEqual([]);
    });
    test("LUCID lists them as left out", async () => {
      const o = await run({ start: "left out", files: everywhere });
      expect(named.filter((n) => !o.names.some((x) => x.endsWith(`/${n}`)))).toEqual([]);
      expect({ said: o.said !== "", loaded: o.loaded }).toEqual({ said: true, loaded: [] });
    });
  });

  describe("LUCID starts only an omp version it was tested with", () => {
    const pinned = (JSON.parse(readFileSync(join(REPO, "package.json"), "utf8")) as { dependencies: Record<string, string> }).dependencies["@oh-my-pi/pi-coding-agent"]!;
    for (const start of STARTS) {
      test(`${start}: another version is not started, and the user reads why`, async () => {
        const o = await run({ start, otherOmp: "99.0.0" });
        expect({ ran: o.ran, given: o.given }).toEqual({ ran: false, given: [] });
        if (start === "side completion") return; // it answers with no text, by design
        expect(o.said).toContain("99.0.0");
        expect(o.said).toMatch(/repair|reinstall/i);
      });
    }
    test("chat: the pinned version is, wherever it is installed", async () => {
      const o = await run({ start: "chat", otherOmp: pinned });
      expect({ ran: o.ran, hiddenRan: o.hiddenRan }).toEqual({ ran: true, hiddenRan: false });
    });
  });
});
