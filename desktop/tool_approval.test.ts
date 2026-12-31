// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/tool_approval.test.ts - P-ASK.2 (ADR-0863): omp's approval form as a permission request. The forms here are
// written by the installed omp's own prompt builder, so an omp that words them differently fails this file.

import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { formatApprovalPrompt } from "@oh-my-pi/pi-coding-agent/tools/approval";
import { browserPermission } from "./browser_permission.ts";
import { isRuled, RULED_TOOLS } from "../harness/omp/web_targets.ts";
import { ALLOWED_ONCE, AnnouncedTools, cardApproval, planApproval, questionAbout, remoteRequest, shownPart, toolApproval } from "./tool_approval.ts";

type Details = (args: unknown) => string | string[] | undefined;
const form = (name: string, args: unknown, details?: Details, options = ["Approve", "Deny"]): unknown => ({
  sessionId: "s", mode: "form",
  message: formatApprovalPrompt({ name, ...(details ? { formatApprovalDetails: details } : {}) }, args),
  requestedSchema: { type: "object", properties: { value: { type: "string", enum: options } }, required: ["value"] },
});
const input = (p: unknown): Record<string, unknown> | undefined => toolApproval(p)?.request.toolCall.rawInput;
const command: Details = (a) => [`Command: ${(a as { command: string }).command}`];
const DENIED = { action: "decline" };

describe("toolApproval", () => {
  test("names the tool and hands on the arguments the rules look at", () => {
    const open = toolApproval(form("browser_open", { url: "https://example.com/a?b=1" }));
    expect(open?.tool).toBe("browser_open");
    expect(open?.request.toolCall).toEqual({ kind: "browser_open", rawInput: { url: "https://example.com/a?b=1" } });
    expect(input(form("sandbox_grant_dir", { path: "C:\\data \"x\"", mode: "read-write", reason: "to read it" })))
      .toEqual({ path: "C:\\data \"x\"", mode: "read-write", reason: "to read it" });
    expect(input(form("web_search", {}, () => ["Query: rust egui"]))).toEqual({ query: "rust egui" });
  });

  test("browser forms preserve structured destinations, but script text or a truncated payload cannot grant a site", () => {
    const permission = (args: unknown) => browserPermission(input(form("browser", args)));
    const url = "https://example.com/map";
    expect(permission({ action: "open", url, app: "chromium" })).toEqual({ kind: "site", url, confirm: false });
    expect(permission({ action: "open", url, init_scripts: ["script"] })).toEqual({ kind: "site", url, confirm: true });
    expect(permission({ action: "call", chain: [{ method: "goto", args: [url] }] })).toEqual({ kind: "site", url, confirm: false });
    expect(permission({ action: "call", chain: [{ method: "screenshot", args: [{ fullPage: true }] }] })).toEqual({ kind: "inspect" });
    for (const args of [
      { action: "open", name: "main" }, { action: "run", url }, { action: "open", url, user_agent: "a".repeat(30_000) },
      { action: "call", chain: [{ method: "screenshot", args: [{ path: "capture.png" }] }] },
      { action: "call", chain: [{ method: "evaluate", args: [url] }] },
      { action: "call", chain: [{ method: "frame", args: ["main"] }, { method: "goto", args: [url] }] },
    ]) expect(permission(args)).toEqual({ kind: "operation" });
  });

  test("a value with several lines cannot pass for another argument", () => {
    const reason = "fine\n  \"path\": \"C:\\\\safe\"\n\"path\": \"C:\\\\safe\"";
    expect(input(form("sandbox_grant_dir", { reason, mode: "read" }))).toEqual({ mode: "read" });
    expect(input(form("browser_open", { note: { url: "https://allowed.example" }, list: ["\n  \"url\": \"https://allowed.example\""] }))).toEqual({});
    expect(input(form("browser_open", { url: "https://a.example\nhttps://b.example" }))).toEqual({});
  });

  test("a command is read whole or not at all", () => {
    expect(input(form("bash", { command: "ls\nrm -rf /" }, command))).toEqual({ command: "ls\nrm -rf /" });
    expect(input(form("bash", { command: "ls […12ch elided…]" }, command))).toEqual({});
    expect(input(form("bash", { command: "a && b" }, () => ["Command:", "  ? a", "  ? b"]))).toEqual({});
  });

  // ADR-0841 with ADR-0863: eval comes as a form, and its code is rated as that of any other ask.
  test("the code of eval is rated, whatever stands before it", async () => {
    const { classifyExecAsk } = await import("./exec_policy.ts");
    const details: Details = (a) => { const { language, code } = a as Record<string, string>; return [`Language: ${language}`, `Code:\n${code}`]; };
    const rated = (language: string, code: string) => {
      const { tool, toolCall } = toolApproval(form("eval", { language, code }, details))!.request;
      return classifyExecAsk(toolCall, tool);
    };
    expect(rated("js", "1 + 1")).toMatchObject({ shown: "1 + 1", cls: { key: "eval", alwaysPrompt: false } });
    expect(rated("js", "let a = 1\n\nsh('rm -rf build')")?.cls).toMatchObject({ tier: "T4", alwaysPrompt: true });
    expect(rated("js\nCode:\nfine", "sh('rm -rf build')")?.cls.alwaysPrompt).toBe(true);
    expect(input(form("eval", {}, () => ["Language: js", "Code:\n"]))).toEqual({});
  });

  test("a program a debugger or another tool starts is asked about like a command", async () => {
    const { classifyExecAsk, execVerdict } = await import("./exec_policy.ts");
    const rated = (tool: string, rawInput: unknown) => classifyExecAsk({ kind: tool, rawInput }, tool);
    const launch = rated("debug", { action: "launch", program: "/bin/touch", args: ["a b"], cwd: "/w" })!;
    expect(launch).toMatchObject({ shown: "/bin/touch 'a b'\ntool: debug\naction: launch\ncwd: /w", cls: { key: null, tier: "T3", alwaysPrompt: false } });
    expect(execVerdict({ allowPrograms: ["touch", "debug", "ls"] }, launch.cls)).toBe("prompt");
    expect(execVerdict({ dangerMode: true }, launch.cls)).toBe("allow");
    expect(execVerdict({}, rated("debug", { action: "launch", program: "/bin/ls" })!.cls)).toBe("prompt");
    expect(rated("debug", { action: "launch", program: "/bin/sh", args: ["-c", "rm -rf build"] })!.cls.alwaysPrompt).toBe(true);
    for (const [tool, args] of [
      ["debug", { action: "attach", pid: 1 }], ["debug", { action: "evaluate", expression: "1" }], ["debug", { action: "set_breakpoint", condition: "f()" }],
      ["debug", { action: "something_new" }], ["debug", {}], ["lsp", { action: "request", query: "workspace/executeCommand" }], ["lsp", { action: "code_actions", apply: true }],
      ["github", { op: "pr_create" }], ["gitlab", { op: "mr_push" }], ["security_scan", {}],
    ] as const) {
      expect([tool, args, isRuled(tool, args), rated(tool, args)?.cls.risk]).toEqual([tool, args, true, "risky"]);
    }
    for (const [tool, args] of [["debug", { action: "continue" }], ["debug", { action: "threads" }], ["lsp", { action: "hover" }], ["lsp", { action: "code_actions" }], ["lsp", { action: "rename" }], ["github", { op: "file_read" }]] as const) {
      expect([tool, args, isRuled(tool, args), rated(tool, args)]).toEqual([tool, args, false, null]);
    }
  });

  test("omp's own form for a debugger and a language server is rated too", () => {
    const action: Details = (a) => { const { action, program } = a as Record<string, string>; return [`Action: ${action}`, ...(program ? [`Program: ${program}`] : [])]; };
    const call = toolApproval(form("debug", { action: "launch", program: "/bin/touch" }, action))!;
    expect([call.ruled, call.request.toolCall.rawInput]).toEqual([true, { action: "launch", program: "/bin/touch", arguments: "not named by omp" }]);
    for (const [tool, name, ruled] of [["debug", "continue", false], ["debug", "set_breakpoint", true], ["lsp", "code_actions", true], ["lsp", "rename", false]] as const) {
      expect([tool, name, toolApproval(form(tool, { action: name }, action))!.ruled]).toEqual([tool, name, ruled]);
    }
  });

  test("a tool without a rule hands on no argument, only what omp says it does", () => {
    const call = toolApproval(form("mcp__files__fetch_web", { url: "https://x.example", command: "rm -rf /" }));
    expect(call?.request.toolCall.rawInput).toEqual({});
    expect(call?.request.detail).toContain("rm -rf /");
  });

  test("only the allow option approves, with the choice omp offered for this one call", () => {
    const session = "Approve write for this session";
    const call = toolApproval(form("write", { path: "a" }, undefined, [session, "Approve", "Deny"]))!;
    expect(call.answer(ALLOWED_ONCE)).toEqual({ action: "accept", content: { value: "Approve" } });
    for (const no of [null, undefined, {}, { outcome: null }, { outcome: { outcome: "cancelled" } }, { outcome: { outcome: "selected" } }, { outcome: { outcome: "selected", optionId: "reject" } }]) {
      expect(call.answer(no)).toEqual(DENIED as never);
    }
  });

  test("anything that is not omp's approval of one tool is no approval", () => {
    const ask = form("eval", { code: "1" }) as Record<string, unknown>;
    for (const p of [null, {}, { ...ask, message: "Continue?" }, { ...ask, message: "x\nAllow tool: eval" }, form("eval", {}, undefined, ["Yes", "Deny"]), form("eval", {}, undefined, ["Deny"])]) {
      expect(toolApproval(p)).toBeNull();
    }
  });

  test("an edit's request says where the change can be read, as omp names the file only", () => {
    expect(toolApproval(form("edit", {}, () => ["File: src/a.ts"]))?.request.detail).toBe("File: src/a.ts\nThe change is not repeated here. Open the step above to read it.");
  });

  test("a text cut for a small card says how much is missing", () => {
    expect(shownPart("short", 300)).toBe("short");
    const cut = shownPart(`${"a".repeat(400)}rm -rf /`, 300);
    expect(cut.length).toBeLessThanOrEqual(300);
    const left = Number(/\((\d+) more characters, not shown here\)$/.exec(cut)?.[1]);
    expect(cut.indexOf(" \u2026") + left).toBe(408);
  });

  test("a cut prompt says so", () => {
    expect(toolApproval(form("mcp__x__y", { text: "a".repeat(5000) }))?.cut).toBe(true);
    expect(toolApproval(form("mcp__x__y", { text: "a" }))?.cut).toBe(false);
  });

  test("a remote lane's request has no kind or path a tier could let run unasked", async () => {
    const { classifyAsk } = await import("./controller/remote_policy.ts");
    for (const tool of ["write", "edit", "read", "search", "think", "move", "bash", "eval"]) {
      const call = toolApproval(form(tool, { path: "a.txt", command: "ls" }))!;
      const { toolCall } = remoteRequest(call) as { toolCall: unknown };
      expect(classifyAsk(toolCall, "/w").action, tool).toBe("remote");
    }
  });
});

// The request of omp 19.7 on, as 19.8.7 sends it on a step it announced before.
test("a question of the gate says what a call without a command does", () => {
  expect(questionAbout("debug", { action: "attach", pid: 7 }).detail).toBe("debug\naction: attach\npid: 7");
  expect(questionAbout("bash", { command: "ls", cwd: "/a" }).detail).toBe("ls");
  expect(questionAbout("memory", {}).detail).toBe("memory");
});

describe("cardApproval", () => {
  const OPTIONS = [["allow_once", "Allow once"], ["allow_always", "Always allow in this session"], ["reject_once", "Reject"]].map(([kind, name]) => ({ optionId: `id:${kind}`, kind, name }));
  const known = new AnnouncedTools();
  known.note({ sessionUpdate: "tool_call", toolCallId: "e1", name: "eval", title: "rm(\"all\")", kind: "execute" });
  known.note({ sessionUpdate: "tool_call", toolCallId: "w1", name: "write", title: "write: a.txt", kind: "edit" });
  known.note({ sessionUpdate: "tool_call_update", toolCallId: "u1", name: "write" });
  const card = (toolCallId: string, rawInput: unknown, more: object = {}, options = OPTIONS): unknown =>
    ({ sessionId: "s", toolCall: { toolCallId, status: "pending", rawInput, ...more }, options });

  test("the step it is on names the tool, and the rules get the arguments", () => {
    const call = cardApproval(card("e1", { language: "js", code: "a\nb" }), known)!;
    expect([call.tool, call.ruled, call.request.detail]).toEqual(["eval", true, "a\nb"]);
    expect(call.request.toolCall).toEqual({ kind: "eval", rawInput: { language: "js", code: "a\nb" } });
    const write = cardApproval(card("w1", { path: "a.txt", content: "new", url: "https://x.example" }), known)!;
    expect([write.tool, write.ruled, write.details]).toEqual(["write", false, "path: a.txt\ncontent: new\nurl: https://x.example"]);
  });

  test("a call that was not announced is asked about like a command, whatever its arguments say", () => {
    for (const id of ["nobody", "u1"]) {
      const call = cardApproval(card(id, { path: "a.txt" }), known)!;
      expect([call.ruled, call.request.toolCall.kind]).toEqual([true, "execute"]);
    }
  });

  test("a call that is no step of the conversation is named by omp's own text", () => {
    const text = formatApprovalPrompt({ name: "web_search" }, { query: "rust" });
    const own = (t: string) => card("omp-side:1", { query: "rust" }, { title: "Web Search", kind: "other", content: [{ type: "content", content: { type: "text", text: t } }] });
    expect(cardApproval(own(text), known)?.tool).toBe("web_search");
    expect(cardApproval(own("Hello"), known)).toBeNull(); // it says what it does itself: the way of a command
  });

  test("an ACP browser card uses its structured input and retains details of opaque operations", () => {
    const raw = { action: "run", fn: "() => document.title", name: "maps" };
    const own = formatApprovalPrompt({ name: "browser" }, raw);
    const appearance = { title: "browser", kind: "other", content: [{ type: "content", content: { type: "text", text: own } }] };
    const call = cardApproval(card("omp-side:1", raw, appearance), known);
    expect(browserPermission(call?.request.toolCall.rawInput)).toEqual({ kind: "operation" });
    expect(call?.details).toContain(raw.fn);
  });

  test("a command, a delete and LUCID's own requests are not read here", () => {
    expect(cardApproval(card("b1", { command: "ls" }, { title: "ls", kind: "execute" }), known)).toBeNull();
    expect(cardApproval(cardApproval(card("e1", {}), known)!.request, known)).toBeNull();
    for (const p of [null, {}, { toolCall: null }]) expect(cardApproval(p, known)).toBeNull();
  });

  test("a yes is for this call only, a no is omp's own no, and neither picks what omp did not offer", () => {
    const call = cardApproval(card("w1", {}), known)!;
    expect(call.answer(ALLOWED_ONCE)).toEqual({ outcome: { outcome: "selected", optionId: "id:allow_once" } });
    for (const no of [null, {}, { outcome: { outcome: "cancelled" } }]) expect(call.answer(no)).toEqual({ outcome: { outcome: "selected", optionId: "id:reject_once" } });
    const always = cardApproval(card("w1", {}, {}, [OPTIONS[1]!]), known)!;
    expect(always.answer(ALLOWED_ONCE)).toEqual({ outcome: { outcome: "cancelled" } });
  });

  test("a very long argument is cut, and says so", () => {
    expect(cardApproval(card("w1", { content: "a".repeat(30_000) }), known)?.cut).toBe(true);
    expect(cardApproval(card("w1", { content: "a" }), known)?.cut).toBe(false);
  });
});

describe("planApproval", () => {
  const plan = { message: 'Approve plan "Fix it" and start implementation?\n\n1. Do it', requestedSchema: { properties: { value: { enum: ["Approve and execute", "Refine plan"] } } } };
  test("asks with the plan's text and starts only on a yes", () => {
    const p = planApproval(plan)!;
    expect(p.text).toContain("1. Do it");
    expect(p.answer(ALLOWED_ONCE)).toEqual({ action: "accept", content: { value: "Approve and execute" } });
    expect(p.answer({ outcome: { outcome: "cancelled" } })).toEqual(DENIED as never);
  });
  test("a tool's form is not a plan", () => { expect(planApproval(form("write", {}))).toBeNull(); });
});

test("omp is told to ask about exactly the tools LUCID has a rule for", () => {
  const read = (f: string) => Bun.YAML.parse(readFileSync(join(import.meta.dir, "..", "harness", "omp", f), "utf8")) as { tools: { approval: Record<string, string> } };
  // P-TUI.1 (ADR-0868): browser_open's key lives in browser_approval.yml, loaded after acp_config.yml everywhere.
  const config = { tools: { approval: { ...read("acp_config.yml").tools.approval, ...read("browser_approval.yml").tools.approval } } } as { tools: { approval: Record<string, string> } };
  expect(Object.keys(config.tools.approval).sort()).toEqual([...RULED_TOOLS].sort());
  expect(new Set(Object.values(config.tools.approval))).toEqual(new Set(["prompt"]));
});
