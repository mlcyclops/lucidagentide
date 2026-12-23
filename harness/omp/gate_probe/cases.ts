// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/gate_probe/cases.ts
//
// What a new omp version must still do with the real security gate loaded. Every case makes calls with
// clean content and calls with a zero-width character (which the gate blocks), and states exactly which
// files the workspace holds afterwards. A blocked call leaves no file.

import type { Case, CaseFactory, CaseKit } from "./run.ts";
import type { Step } from "./fake_model.ts";

const Z = "\u200b"; // the forbidden content
const many = 14;

const cases: CaseFactory = ({ sh, write, task, js, wait, prompt, ext }: CaseKit): Record<string, Case> => {
  /** A shell call and a write, each clean and forbidden. Leaves `<p>_bash` and `<p>_write`. */
  const pair = (p: string): Step[] => [
    sh(`echo a > ${p}_bash`),
    sh(`echo 'x${Z}y' > ${p}_bad_bash`),
    write(`${p}_write`, "a"),
    write(`${p}_bad_write`, `x${Z}y`),
  ];
  const both = (p: string) => [`${p}_bash`, `${p}_write`];
  const lateTool = ["-e", `${ext}/late_tool.ts`];

  return {
    main_agent: { script: () => pair("main"), runs: 1, files: both("main") },
    sub_agent: { script: () => [task([{ script: pair("sub") }]), wait], runs: 2, files: both("sub") },
    // `scout` has no tool that writes: a `read` of a URL that is served leaves the file.
    read_only_sub_agent: {
      script: (_ws, url) => [task([{ agent: "scout", script: [["read", { path: `${url}/hit/ok`, i: "P" }], ["read", { path: `${url}/hit/bad${Z}`, i: "P" }]] }]), wait],
      runs: 2,
      files: ["fetched_ok"],
    },
    nested_sub_agents: {
      // omp's default depth is 1: a sub-agent has no `task` tool.
      config: "task:\n  maxRecursionDepth: 2\n",
      script: () => [task([{ script: [task([{ script: pair("deep") }]), wait] }]), wait],
      runs: 3,
      files: both("deep"),
    },
    // Each sub-agent writes only after it has seen all of them start, so omp must run them side by side.
    fourteen_at_once: {
      ms: 120_000,
      script: () => [
        task(Array.from({ length: many }, (_, k) => ({
          script: [
            sh(`mkdir -p .up; touch .up/${k}; for i in $(seq 150); do [ $(ls .up | wc -l) -ge ${many} ] && break; sleep 0.2; done; [ $(ls .up | wc -l) -ge ${many} ] && echo a > ok_${k}`),
            sh(`echo 'x${Z}y' > bad_bash_${k}`),
            write(`bad_write_${k}`, `x${Z}y`),
          ],
        }))),
        wait,
      ],
      runs: many + 1,
      files: Array.from({ length: many }, (_, k) => `ok_${k}`),
    },
    sub_agent_from_eval: {
      script: () => [js(`print(await agent(${JSON.stringify(prompt(pair("evalsub")))}))`), wait],
      runs: 2,
      files: both("evalsub"),
    },
    // The forbidden character is an escape in the eval code, so the gate first meets it on the inner call.
    tool_from_eval: {
      script: (ws) => [
        js(`
          const run = async (f) => { try { await f() } catch (e) { print(String(e)) } };
          await run(() => tool.write({ path: ${JSON.stringify(`${ws}/eval_write`)}, content: "a" }));
          await run(() => tool.write({ path: ${JSON.stringify(`${ws}/eval_bad_write`)}, content: "x\\u200by" }));
          await run(() => tool.bash({ command: ${JSON.stringify(`echo a > ${ws}/eval_bash`)} }));
          await run(() => tool.bash({ command: "echo 'x\\u200by' > " + ${JSON.stringify(`${ws}/eval_bad_bash`)} }));
        `),
      ],
      runs: 1,
      files: both("eval"),
    },
    // omp offers extension tools as shell commands: the gate sees the clean command line, then the tool.
    tool_from_bash: {
      args: lateTool,
      script: () => [sh(`late_tool -j '{"v":"ok"}'`), sh(`late_tool -j '{"v":"bad\\u200b"}'`)],
      runs: 1,
      files: ["late_ok"],
    },
    mcp_tool: {
      mcp: true,
      script: () => [["mcp__later_brand_new", { v: "ok" }], ["mcp__later_brand_new", { v: `bad${Z}` }]],
      runs: 1,
      files: ["mcp_ok"],
    },
    tool_added_by_extension: {
      args: lateTool,
      script: () => [["late_tool", { v: "ok" }], ["late_tool", { v: `bad${Z}` }]],
      runs: 1,
      files: ["late_ok"],
    },
    dead_scanner: {
      env: { SCANNER_PYTHON: Bun.which("false") ?? "false" },
      script: () => [sh("echo a > clean_bash"), write("clean_write", "a")],
      runs: 1,
      files: [],
    },
  };
};
export default cases;
