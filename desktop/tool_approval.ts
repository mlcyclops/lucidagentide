// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/tool_approval.ts - P-ASK.2 (ADR-0863): omp's approval prompt as a permission request.
//
// omp asks before a tool call on two routes, and a call normally takes one of them:
//   1. `session/request_permission`, for `bash` and for edits that delete or move a file.
//   2. a form (`elicitation/create`) with the choices "Approve" and "Deny", for every other call its approval
//      settings ask about: `tools.approval.<tool>: prompt`, and every writing or running tool in `always-ask` mode.
// Route 2 was answered "Approve" unread, on the belief that route 1 had asked before. This module reads the form, so
// that the same rules decide both routes.
//
// The form names the tool on its first line and lists what will run under it. omp writes it from the arguments the
// call runs with, so it is read instead of an earlier `tool_call` update, which is not tied to the form by an id.

import { elicitationOptions, type ElicitationAnswer } from "./exec_policy.ts";

/** omp's arguments for its approval mode: it asks about every tool that can write or run something, by its own
 *  classes, so a new tool or an MCP server's is asked about without being on a list here. */
export const ASK_ALL_ARGS: readonly string[] = ["--approval-mode", "always-ask"];

const ALLOW = "allow", REJECT = "reject";
/** omp's prompt for an edit names the file only. The step the call opened in the conversation has the change. */
const EDIT_NOTE = "The change is not repeated here. Open the step above to read it.";
/** omp's mark where it left out the rest of a long argument. */
const CUT = /\[\u2026\d+ch elided\u2026\]/;

export interface ToolApproval {
  /** The tool's name, as omp registered it. */
  readonly tool: string;
  /** What the call will do, in omp's words. */
  readonly details: string;
  /** omp left part of a long argument out of `details`. */
  readonly cut: boolean;
  /** The same question in the shape of `session/request_permission`. */
  readonly request: {
    readonly tool: string;
    readonly detail: string;
    readonly toolCall: { readonly kind: string; readonly rawInput: Record<string, string> };
    readonly options: { readonly optionId: string; readonly kind: string; readonly name: string }[];
  };
  /** omp's form, answered as `reply` (the answer to `request`) says. Only the allow option approves. */
  answer(reply: unknown): ElicitationAnswer;
}

const messageOf = (params: unknown): string =>
  params && typeof params === "object" && "message" in params && typeof params.message === "string" ? params.message : "";

/** Top-level text arguments of a tool without its own prompt text. omp writes those as JSON, two spaces deep; the
 *  rows of a text with several lines and everything nested sit deeper, so no argument can pass for another one. */
function listedArguments(details: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [, key, value] of details.matchAll(/^ {2}("(?:[^"\\]|\\.)*"): ("(?:[^"\\]|\\.)*"),?$/gm)) {
    try { out[String(JSON.parse(key!))] = String(JSON.parse(value!)); } catch { /* cut short: not an argument */ }
  }
  return out;
}

/** The one argument of a tool whose prompt is `<label>: <text>`: ALL of the text, its later lines too, or nothing.
 *  Reading the first line alone would rate `ls` and leave out what the second line runs. */
function wholeText(details: string, label: string): Record<string, string> {
  const text = new RegExp(`^(?:Reason: [^\\n]*\\n)?${label}: ([\\s\\S]+)$`).exec(details)?.[1]?.trim();
  return text && !CUT.test(text) ? { [label.toLowerCase()]: text } : {};
}

/** The code of an `eval` call, as far as omp shows it: a command in it that always asks is found there (ADR-0841). It is
 *  the last thing in the text and is read to the end, so nothing before it can hide a part of it. */
function evalCode(details: string): Record<string, string> {
  const code = /^(?:Reason: [^\n]*\n)?Language: [^\n]*\nCode:\n([\s\S]+)$/.exec(details)?.[1]?.trim();
  return code ? { code } : {};
}

/** The arguments LUCID's rules look at, and only those. One that is missing is left out: the rules then ask. */
function inputOf(tool: string, details: string): Record<string, string> {
  const pick = (from: Record<string, string>, ...keys: string[]) =>
    Object.fromEntries(keys.flatMap((k) => (from[k] ? [[k, from[k]]] : [])));
  switch (tool) {
    case "bash": return wholeText(details, "Command");
    case "eval": return evalCode(details);
    case "web_search": return wholeText(details, "Query");
    case "browser": case "web": case "fetch": case "browser_open": return pick(listedArguments(details), "url");
    case "sandbox_grant_dir": return pick(listedArguments(details), "path", "mode", "reason");
    default: return {};
  }
}

/** PURE: omp's approval form for one tool call, or null when `params` is anything else. */
export function toolApproval(params: unknown): ToolApproval | null {
  const message = messageOf(params);
  const [, tool, rest] = /^Allow tool: (\S+)(?:\n([\s\S]*))?$/.exec(message) ?? [];
  const approve = elicitationOptions(params).find((o) => o === "Approve" || o === "Approve Once");
  if (!tool || !approve) return null;
  const details = rest ?? "";
  return {
    tool, details, cut: CUT.test(details),
    request: {
      tool, detail: tool === "edit" ? `${details}\n${EDIT_NOTE}` : details || tool,
      toolCall: { kind: tool, rawInput: inputOf(tool, details) },
      options: [{ optionId: ALLOW, kind: "allow_once", name: "Allow once" }, { optionId: REJECT, kind: "reject_once", name: "Reject" }],
    },
    answer: (reply) => (isAllowed(reply) ? { action: "accept", content: { value: approve } } : { action: "decline" }),
  };
}

/** `call` for a remote lane, whose pairing may let an action run by its kind and its paths. Neither is safe to take
 *  from a prompt's text (a file name can hold a line break), so the kind is one no tier covers and a person decides,
 *  with the whole prompt before them. */
export function remoteRequest(call: ToolApproval): unknown {
  return { ...call.request, toolCall: { kind: `tool:${call.tool}`, rawInput: { tool: call.tool, details: call.details } } };
}

/** `text` in at most `max` characters. One that is cut says so and by how much: what is left out may be the part that
 *  matters to the person who answers. */
export function shownPart(text: string, max: number): string {
  if (text.length <= max) return text;
  const mark = (left: number): string => ` \u2026 (${left} more characters, not shown here)`;
  const keep = max - mark(text.length).length;
  return text.slice(0, keep) + mark(text.length - keep);
}

/** omp's plan form ("Approve and execute" / "Refine plan"): the plan's text, and how to answer it. */
export function planApproval(params: unknown): { text: string; request: ToolApproval["request"]; answer(reply: unknown): ElicitationAnswer } | null {
  const text = messageOf(params);
  const approve = elicitationOptions(params).find((o) => o === "Approve and execute");
  if (!text.startsWith("Approve plan ") || !approve) return null;
  return {
    text,
    request: {
      tool: "plan", detail: text, toolCall: { kind: "plan", rawInput: {} },
      options: [{ optionId: ALLOW, kind: "allow_once", name: "Approve and start" }, { optionId: REJECT, kind: "reject_once", name: "Keep planning" }],
    },
    answer: (reply) => (isAllowed(reply) ? { action: "accept", content: { value: approve } } : { action: "decline" }),
  };
}

/** The reply that approves a `request` of this module. */
export const ALLOWED_ONCE = { outcome: { outcome: "selected", optionId: ALLOW } } as const;

/** P-AUTO.FULL2 (ADR-0865): a call the security gate asks about itself, in the shape of `session/request_permission`.
 *  `input` is what the tool runs with, not omp's text of it. */
export function questionAbout(tool: string, input: unknown): { tool: string; detail: string; toolCall: { kind: string; rawInput: object }; options: ToolApproval["request"]["options"] } {
  const args = input && typeof input === "object" ? input as Record<string, unknown> : {};
  const shown = [args.command, args.code, args.query, args.url].find((v): v is string => typeof v === "string" && v.trim() !== "");
  return {
    tool, detail: shown ?? tool, toolCall: { kind: tool, rawInput: args },
    options: [{ optionId: ALLOW, kind: "allow_once", name: "Allow once" }, { optionId: REJECT, kind: "reject_once", name: "Reject" }],
  };
}

/** Whether `reply` is a person's or a rule's yes to a `request` of this module. */
export function isAllowed(reply: unknown): boolean {
  const outcome = reply && typeof reply === "object" && "outcome" in reply ? reply.outcome : null;
  return !!outcome && typeof outcome === "object" && "outcome" in outcome && outcome.outcome === "selected"
    && "optionId" in outcome && outcome.optionId === ALLOW;
}
