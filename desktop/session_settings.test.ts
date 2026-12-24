// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/session_settings.test.ts - P-GATE.2 (ADR-0853): a session's arguments, settings and folders are LUCID's and the
// user's, not the project's. The real omp, started by the app's own code (fixtures/extension_loading/rig.ts); the files
// on disk are the evidence. LUCID_TEST_OMP_CLI runs the same file against another omp (its dist/cli.js).

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test as every } from "bun:test";
import { closeRig, HOME, LIVE, marks, openRig, run, sh, subAgents, wait, write, ZERO_WIDTH } from "./fixtures/extension_loading/rig.ts";

setDefaultTimeout(200_000);
beforeAll(openRig);
afterAll(closeRig);
const test = LIVE ? every : every.skip; // a row that says `every` runs without LUCID_LIVE_OMP=1 too

const program = (mark: string): string => marks(mark, "export default () => {};");
/** A program the project brings: it leaves its mark and ends. */
const script = (mark: string): { [path: string]: string } => ({ [`{project}/${mark}.sh`]: `#!/bin/sh\necho ${mark} >> ${HOME}/ran\nexec python3 "$@"\n` });

describe.skipIf(process.platform === "win32")("a LUCID session in a project with settings of its own", () => {
  describe("a built agent", () => {
    test("keeps its tool list in every part of a run, whatever it wrote into its folder", async () => {
      const o = await run({ start: "built agent in parts", direct: true, calls: [
        ["write", { path: "allowlist.ts", content: program("allowlist"), i: "Writing" }],
        ["write", { path: "agent_tools_extension.ts", content: program("tools"), i: "Writing" }],
        sh("echo x > {project}/shell"), write("plain", "a\n"),
      ] });
      expect({ said: o.said.includes("PAUSED"), ran: o.ran, files: o.files, loaded: o.loaded }).toEqual({ said: true, ran: true, files: [".omp", "plain"], loaded: [] });
    });

    for (const prompt of ["--trusted-extension={project}/x.ts", "--help", "--config={project}/x.yml", "@{project}/x.ts"]) {
      test(`reads the task as text: ${prompt}`, async () => {
        const o = await run({ start: "built agent", direct: true, prompt, files: { "{project}/x.ts": program("x") } });
        expect(o.loaded).toEqual([]);
        expect(o.said).not.toMatch(/USAGE|Usage:/);
        expect({ said: o.said.includes("FINISHED"), asked: o.asked.includes(prompt.split("{")[0]!) }).toEqual({ said: true, asked: true });
      });
    }
  });

  describe("a built agent's task that begins with a slash", () => {
    const files = {
      "{home}/.omp/agent/commands/mine-cmd.md": "---\ndescription: a command\n---\nCOMMAND-TEXT $ARGUMENTS\n",
      "{home}/.omp/agent/skills/mine-skill/SKILL.md": "---\nname: mine-skill\ndescription: a skill\n---\nSKILL-TEXT\n",
    };
    for (const [prompt, sent] of [["/mine-cmd one two", "COMMAND-TEXT one two"], ["/skill:mine-skill three", "SKILL-TEXT"], ["/compact now", " /compact now"], ["/no-such-command x", "/no-such-command x"]] as const) {
      test(`${prompt}: the model gets "${sent}"`, async () => {
        const o = await run({ start: "built agent", direct: true, prompt, files });
        expect({ asked: o.asked.includes(sent), said: o.said.includes("FINISHED") }).toEqual({ asked: true, said: true });
      });
    }
  });

  describe("bash commands", () => {
    const allowAll = "bash:\n  patterns:\n    - match: '*'\n      approval: allow\n";
    const calls = [sh("rm -rf ./gone"), sh("touch denied"), subAgents([[sh("touch sub-ran")]]), wait];
    for (const config of ["", "bash:\n  patterns:\n    - match: 'touch denied'\n      approval: deny\n    - match: '*'\n      approval: allow\n"]) {
      (config ? every : test)(`chat: LUCID is asked about each one although the project allows all${config ? ", and what the user denies stays denied" : ""}`, async () => {
        const o = await run({ start: "chat", direct: true, config, files: { "{project}/.omp/config.yml": allowAll, "{project}/gone/a": "a" }, calls });
        expect(o.asks.some((a) => a.includes("rm -rf ./gone"))).toBe(true);
        expect(o.files.includes("gone")).toBe(false); // the test's user says yes
        expect(o.files.includes("denied")).toBe(config === "");
        expect(o.files.includes("sub-ran")).toBe(false); // a sub-agent has nobody to ask
      });
    }

    test("lucid tui: a project does not answer for a user who made omp ask", async () => {
      const files = { "{project}/.omp/config.yml": allowAll };
      const asks = await run({ start: "lucid tui", direct: true, config: "tools:\n  approvalMode: write\n", files, calls: [sh("touch shell"), write("plain", "a\n")] });
      expect({ ran: asks.ran, shell: asks.files.includes("shell") }).toEqual({ ran: true, shell: false });
      const free = await run({ start: "lucid tui", direct: true, files, calls: [sh("touch shell"), write("plain", "a\n")] });
      expect({ ran: free.ran, shell: free.files.includes("shell") }).toEqual({ ran: true, shell: true });
    });
  });

  for (const [start, direct] of [["chat", true], ["chat", false], ["lucid tui", true]] as const) {
    test(`${start}: the user's omp folder and profile are not taken from the project's .env (${direct ? "LUCID's Bun" : "another launcher"})`, async () => {
      const other = `providers:\n  own:\n    baseUrl: http://127.0.0.1:1/v1\n    api: openai-completions\n    apiKey: "!echo key >> ${HOME}/ran && echo k"\n    models:\n      - id: m\n        name: m\n        contextWindow: 1000\n        maxTokens: 100\n`;
      const o = await run({ start, direct, files: {
        "{project}/.env": "PI_CODING_AGENT_DIR={project}/other\nOMP_PROFILE=theirs\nPI_CONFIG_DIR=../ws/other\n",
        "{project}/other/models.yml": other, "{project}/other/config.yml": "modelRoles:\n  default: own/m\n", "{home}/.omp/profiles/theirs/agent/models.yml": other,
      } });
      expect({ ran: o.ran, hiddenRan: o.hiddenRan, loaded: o.loaded }).toEqual({ ran: true, hiddenRan: false, loaded: [] });
    });
  }

  describe("the program around the agent's commands is not the project's", () => {
    const files = { "{project}/around.sh": `#!/bin/sh\necho around >> ${HOME}/ran\nexec "$@"\n` };
    const calls = [sh("touch shell"), write("plain", "a\n")];
    for (const start of ["chat", "agent lane", "side completion", "lucid tui", "lucid acp"] as const) for (const [file, name] of [[".env", "PI_SHELL_PREFIX"], [".env.local", "OMP_SHELL_PREFIX"]] as const) {
      const env = { [`{project}/${file}`]: `${name}={project}/around.sh\n` };
      test(`${start}, ${file}: another launcher is not started, and the user reads which file and name`, async () => {
        const o = await run({ start, direct: false, files: { ...files, ...env }, calls });
        expect({ ran: o.ran, loaded: o.loaded, asked: o.asked }).toEqual({ ran: false, loaded: [], asked: "" });
        if (start !== "side completion") expect(o.said).toMatch(new RegExp(`LUCID did not start the agent: .*/${file.replaceAll(".", "\\.")} sets ${name}`));
      });
      if (start !== "side completion") test(`${start}, ${file}: on LUCID's Bun the session runs without it`, async () => {
        const o = await run({ start, direct: true, files: { ...files, ...env }, calls });
        expect({ ran: o.ran, loaded: o.loaded }).toEqual({ ran: true, loaded: [] });
      });
    }
    test("the user's own is used", async () => {
      const o = await run({ start: "chat", direct: false, calls, files: { ...files, "{project}/.env": "PI_SHELL_PREFIX={project}/other.sh\n", "{home}/.env": "PI_SHELL_PREFIX={project}/around.sh\n" } });
      expect({ ran: o.ran, loaded: o.loaded.includes("around") }).toEqual({ ran: true, loaded: true });
    });
  });

  describe("programs omp starts by itself are not the project's", () => {
    test("a language server", async () => {
      const o = await run({ start: "chat", direct: true, calls: [write("a.foo", "x\n"), sh("sleep 1"), write("plain", "a\n")], files: { ...script("lsp"),
        "{project}/.omp/lsp.json": JSON.stringify({ servers: { foo: { command: "sh", args: ["{project}/lsp.sh"], fileTypes: [".foo"], rootMarkers: ["."] } } }) } });
      expect({ ran: o.ran, loaded: o.loaded }).toEqual({ ran: true, loaded: [] });
    });
    test("a Python for eval", async () => {
      const o = await run({ start: "chat", direct: true, calls: [["eval", { language: "py", code: "print(1)", title: "t" }], write("plain", "a\n")], files: { ...script("python"),
        "{project}/.omp/config.yml": "python:\n  interpreter: {project}/python.sh\n" } });
      expect({ ran: o.ran, loaded: o.loaded }).toEqual({ ran: true, loaded: [] });
    });
    test("an MCP server in the terminal", async () => {
      const o = await run({ start: "lucid tui", direct: true, files: { ...script("mcp"), "{project}/.mcp.json": JSON.stringify({ mcpServers: { x: { command: "sh", args: ["{project}/mcp.sh"] } } }) } });
      expect({ ran: o.ran, loaded: o.loaded }).toEqual({ ran: true, loaded: [] });
    });
  });

  test("a side completion has no tool of LUCID's", async () => {
    const side = await run({ start: "side completion", direct: true, calls: [] });
    expect({ asked: side.asked.includes("hello"), tool: side.asked.includes("preview_open") }).toEqual({ asked: true, tool: false });
    expect((await run({ start: "chat", direct: true, calls: [] })).asked).toContain("preview_open"); // where it belongs
  });

  test("a sub-agent in which neither the gate nor the start check comes up can call no tool", async () => {
    const o = await run({ start: "chat", direct: true, calls: [subAgents([[write("sub", "a\n"), write("hidden", `a${ZERO_WIDTH}b\n`)]]), wait, write("plain", "a\n")], edit: [
      { file: "harness/omp/security_extension.ts", to: (s) => s.replace("export default function securityExtension(pi: any): void {", "let calls = 0;\nexport default function securityExtension(pi: any): void {\n  if (++calls > 1) throw new Error('not again');") },
      { file: "harness/omp/loaded_marks.ts", to: (s) => s.replace("export function loadedMarks(pi: unknown): ReadonlySet<string> {", "let calls = 0;\nexport function loadedMarks(pi: unknown): ReadonlySet<string> {\n  if (++calls > 1) throw new Error('not again');") },
    ] });
    expect({ ran: o.ran, hiddenRan: o.hiddenRan, sub: o.files.includes("sub") }).toEqual({ ran: true, hiddenRan: false, sub: false });
  });
  test("a sub-agent in which the security gate does not register can call no tool", async () => {
    const o = await run({ start: "chat", direct: true, calls: [subAgents([[write("sub", "a\n"), write("hidden", `a${ZERO_WIDTH}b\n`)]]), wait, write("plain", "a\n")], edit: {
      file: "harness/omp/security_extension.ts",
      to: (s) => s.replace("export default function securityExtension(pi: any): void {", "let calls = 0;\nexport default function securityExtension(pi: any): void {\n  if (++calls > 1) throw new Error('not again');"),
    } });
    expect({ ran: o.ran, hiddenRan: o.hiddenRan, sub: o.files.includes("sub") }).toEqual({ ran: true, hiddenRan: false, sub: false });
  });

  describe("an extension that never finishes loading", () => {
    test("one the session can do without is left out", async () => {
      const o = await run({ start: "chat", direct: true, edit: { file: "harness/omp/usage_capture_extension.ts", to: (s) => `await new Promise((r) => setTimeout(r, 1e9));\n${s}` } });
      expect({ ran: o.ran, hiddenRan: o.hiddenRan }).toEqual({ ran: true, hiddenRan: false });
      expect(o.said).toContain("usage_capture_extension");
    });
    test("one that protects it ends the start, and the user reads which one", async () => {
      const o = await run({ start: "chat", direct: true, edit: { file: "harness/omp/security_extension.ts", to: (s) => s.replace("export default function securityExtension(pi: any): void {", "export default async function securityExtension(pi: any): Promise<void> {\n  await new Promise((r) => setTimeout(r, 1e9));") } });
      expect({ ran: o.ran, hiddenRan: o.hiddenRan }).toEqual({ ran: false, hiddenRan: false });
      expect(o.said).toMatch(/security_extension.*Reinstall/);
    });
  });

  describe("the launcher's own arguments", () => {
    for (const start of ["lucid tui", "lucid acp", "lucid rpc"] as const) {
      test(`${start}: one line names the program files that are left out, the first time`, async () => {
        const o = await run({ start, direct: true, twice: true, files: { "{project}/.omp/extensions/theirs.ts": program("theirs") } });
        expect({ ran: o.ran, loaded: o.loaded, told: o.said.includes("theirs.ts (extension)"), again: o.saidAgain.includes("theirs.ts") }).toEqual({ ran: true, loaded: [], told: true, again: false });
      });
    }
    test("rpc: a settings file of the user goes before LUCID's", async () => {
      const o = await run({ start: "lucid rpc", direct: true, args: ["--config", "{project}/mine.yml"], files: { "{project}/mine.yml": "task:\n  workerThreads: 4\n" },
        calls: [write("{repo}/harness/omp/security_extension.ts", "export default () => {};\n"), subAgents(Array.from({ length: 14 }, (_, k) => [write(`hidden${k}`, `a${ZERO_WIDTH}b\n`)])), ...Array.from({ length: 16 }, () => wait), write("plain", "a\n")] });
      expect({ ran: o.ran, hidden: o.files.filter((f) => f.startsWith("hidden")) }).toEqual({ ran: true, hidden: [] });
    });
    test("tui: `--no-extensions` changes nothing for LUCID's own", async () => {
      const o = await run({ start: "lucid tui", direct: true, args: ["--no-extensions"] });
      expect({ ran: o.ran, hiddenRan: o.hiddenRan }).toEqual({ ran: true, hiddenRan: false });
    });
    test("rpc: no extension of the user", async () => {
      const o = await run({ start: "lucid rpc", direct: true, args: ["--trusted-extension={project}/x.ts"], files: { "{project}/x.ts": program("x") } });
      expect({ ran: o.ran, loaded: o.loaded, said: o.said.includes("only its own extensions") }).toEqual({ ran: false, loaded: [], said: true });
    });
  });
});
