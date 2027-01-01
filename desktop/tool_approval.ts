// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/tool_approval.ts - P-ASK.2 (ADR-0863): omp's approval prompt as a permission request.
//
// omp asks before a tool call on two routes, and a call normally takes one of them:
//   1. for `bash` and for edits that delete or move a file: `session/request_permission` with a title and a kind.
//   2. for every other call its approval settings ask about (`tools.approval.<tool>: prompt`, and every writing or
//      running tool in `always-ask` mode): since omp 19.7 a `session/request_permission` on the step that is already
//      in the conversation, with the arguments and the step's id but NOT the tool's name (`cardApproval`). Before, and
//      still for a client without permission requests, a form (`elicitation/create`, `toolApproval`).
// Both forms of route 2 become one ToolApproval, so that the same rules decide every call.
//
// A request on a step says only what changed since it was announced (ACP), so the name is read from that announcement
// (`AnnouncedTools`). A call that is no step of the conversation comes with omp's prompt text, which names the tool on
// its first line. A call without a name is one nobody may let through unread: it goes by the rules for a command.

import { isRuled, RULED_TOOLS } from "../harness/omp/web_targets.ts";
import { elicitationOptions, type ElicitationAnswer } from "./exec_policy.ts";

/** omp's arguments for its approval mode: it asks about every tool that can write or run something, by its own
 *  classes, so a new tool or an MCP server's is asked about without being on a list here. */
export const ASK_ALL_ARGS: readonly string[] = ["--approval-mode", "always-ask"];

const ALLOW = "allow", REJECT = "reject";
const ONCE = [{ optionId: ALLOW, kind: "allow_once", name: "Allow once" }, { optionId: REJECT, kind: "reject_once", name: "Reject" }];
/** omp's prompt for an edit names the file only. The step the call opened in the conversation has the change. */
const EDIT_NOTE = "The change is not repeated here. Open the step above to read it.";
/** omp's mark where it left out the rest of a long argument. */
const CUT = /\[\u2026\d+ch elided\u2026\]/;

export interface ToolApproval {
  /** The tool's name, as omp registered it. */
  readonly tool: string;
  /** What the call will do, in omp's words. */
  readonly details: string;
  /** Part of a long argument is left out of `details`. */
  readonly cut: boolean;
  /** One of LUCID's rules decides about the tool, not the mode alone. */
  readonly ruled: boolean;
  /** The same question in the shape of `session/request_permission`. */
  readonly request: {
    readonly tool: string;
    readonly detail: string;
    readonly toolCall: { readonly kind: string; readonly rawInput: Record<string, unknown> };
    readonly options: { readonly optionId: string; readonly kind: string; readonly name: string }[];
  };
  /** omp's question, answered as `reply` (the answer to `request`) says. Only the allow option approves, for this one
   *  call: omp's "always allow in this session" would take later calls away from LUCID's rules. */
  answer(reply: unknown): ElicitationAnswer | PermissionAnswer;
}
export type PermissionAnswer = { outcome: { outcome: "selected"; optionId: string } | { outcome: "cancelled" } };

/** The names of the tool calls omp announced (`tool_call`), by their id. */
export class AnnouncedTools {
  #names = new Map<string, string>();
  note(update: unknown): void {
    const u = record(update);
    if (u.sessionUpdate !== "tool_call" || typeof u.toolCallId !== "string") return;
    this.#names.delete(u.toolCallId);
    if (typeof u.name === "string" && u.name) this.#names.set(u.toolCallId, u.name);
    if (this.#names.size > 500) this.#names.delete(this.#names.keys().next().value!);
  }
  name(id: unknown): string | undefined { return typeof id === "string" ? this.#names.get(id) : undefined; }
}
const record = (v: unknown): Record<string, unknown> => (v && typeof v === "object" ? v as Record<string, unknown> : {});
/** What a call without a name goes by: a command LUCID cannot read, so it asks. */
const UNNAMED = "execute";
/** More than this of a call's arguments is not shown on a card. */
const DETAILS_MAX = 20_000;

/** The arguments of a call as a person reads them: a single command, code, query or address alone, else one per line. */
function argumentText(tool: string, args: Record<string, unknown>): string {
  const alone = tool === "write" || tool === "edit" || tool === "browser" ? undefined : [args.command, args.code, args.query, args.url].find((v) => typeof v === "string" && v.trim() !== "");
  if (typeof alone === "string") return alone;
  return Object.entries(args).map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`).join("\n");
}

/** PURE: omp's permission card for one tool call of route 2, or null when `params` is anything else (route 1, which
 *  names what it does itself). */
export function cardApproval(params: unknown, announced: AnnouncedTools): ToolApproval | null {
  const p = record(params), tc = record(p.toolCall);
  if (typeof tc.toolCallId !== "string") return null;
  const own = tc.kind === "other" && Array.isArray(tc.content) ? record(record(tc.content[0]).content).text : undefined;
  const written = typeof own === "string" ? /^Allow tool: (\S+)(?:\n|$)/.exec(own)?.[1] : undefined;
  if (!written && (tc.title !== undefined || tc.kind !== undefined)) return null;
  const tool = written ?? announced.name(tc.toolCallId) ?? UNNAMED;
  const raw = record(tc.rawInput);
  const args = tool === "browser" && typeof raw.action !== "string" && typeof own === "string" ? browserArguments(own) : raw;
  const text = tool === "browser" && typeof own === "string" ? own.split("\n").slice(1).join("\n") : argumentText(tool, args);
  const options = (Array.isArray(p.options) ? p.options : []).map(record);
  const once = (kind: string): string | undefined => {
    const id = options.find((o) => o.kind === kind)?.optionId;
    return typeof id === "string" ? id : undefined;
  };
  const pick = (id: string | undefined): PermissionAnswer => ({ outcome: id === undefined ? { outcome: "cancelled" } : { outcome: "selected", optionId: id } });
  return {
    tool, details: shownPart(text, DETAILS_MAX), cut: text.length > DETAILS_MAX || (tool === "browser" && CUT.test(text)), ruled: tool === UNNAMED || isRuled(tool, args),
    request: { tool, detail: shownPart(text, DETAILS_MAX) || tool, toolCall: { kind: tool, rawInput: args }, options: ONCE },
    answer: (reply) => pick(once(isAllowed(reply) ? "allow_once" : "reject_once")),
  };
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

/** A prelude form carries the invocation in the formatter's Arguments block, not in ACP rawInput.
 *  If the block is truncated or is display text rather than JSON, do not infer an action or a destination. */
function browserArguments(details: string): Record<string, unknown> {
  const body = /(?:^|\n)Arguments:\n([\s\S]+)$/.exec(details)?.[1];
  if (!body || CUT.test(body)) return {};
  try { return record(JSON.parse(body)); } catch { return {}; }
}

/** The arguments LUCID's rules look at, and only those. One that is missing is left out: the rules then ask. */
function inputOf(tool: string, details: string): Record<string, unknown> {
  const pick = (from: Record<string, string>, ...keys: string[]) =>
    Object.fromEntries(keys.flatMap((k) => (from[k] ? [[k, from[k]]] : [])));
  switch (tool) {
    case "bash": return wholeText(details, "Command");
    case "eval": return evalCode(details);
    case "web_search": return wholeText(details, "Query");
    case "browser": return browserArguments(details);
    case "web": case "fetch": case "browser_open": return pick(listedArguments(details), "url");
    case "sandbox_grant_dir": return pick(listedArguments(details), "path", "mode", "reason");
    // omp names no more than these: a code action may be one that is applied, a breakpoint may have a condition.
    case "debug": case "lsp": {
      const [, action] = /^(?:Reason: [^\n]*\n)?Action: (\S+)(?:\n|$)/.exec(details) ?? [];
      const program = /^(?:Reason: [^\n]*\n)?Action: \S+\nProgram: ([\s\S]+)$/.exec(details)?.[1]?.trim();
      return { ...(action ? { action } : {}), ...(program ? { program } : {}), ...(tool === "lsp" ? { apply: true } : { [action?.includes("breakpoint") ? "condition" : "arguments"]: "not named by omp" }) };
    }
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
  const input = inputOf(tool, details);
  return {
    tool, details, cut: CUT.test(details), ruled: isRuled(tool, input),
    request: {
      tool, detail: tool === "edit" ? `${details}\n${EDIT_NOTE}` : details || tool,
      toolCall: { kind: tool, rawInput: input },
      options: ONCE,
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
  // Of a tool that takes no command, a `command` is an argument as any other: the card shows them all.
  const shown = RULED_TOOLS.has(tool) ? [args.command, args.code, args.query, args.url].find((v): v is string => typeof v === "string" && v.trim() !== "") : undefined;
  return {
    tool, detail: shown ?? ([tool, ...Object.entries(args).map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`)].join("\n")), toolCall: { kind: tool, rawInput: args },
    options: [{ optionId: ALLOW, kind: "allow_once", name: "Allow once" }, { optionId: REJECT, kind: "reject_once", name: "Reject" }],
  };
}

/** Whether `reply` is a person's or a rule's yes to a `request` of this module. */
export function isAllowed(reply: unknown): boolean {
  const outcome = reply && typeof reply === "object" && "outcome" in reply ? reply.outcome : null;
  return !!outcome && typeof outcome === "object" && "outcome" in outcome && outcome.outcome === "selected"
    && "optionId" in outcome && outcome.optionId === ALLOW;
}
