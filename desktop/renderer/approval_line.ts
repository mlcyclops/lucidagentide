// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/approval_line.ts - P-CHAT.COMPACT1 (ADR-0874): what a tool call asks for, in one line.
//
// A request can carry a whole script. The card shows this line; the full text is one click away. The line is read from
// the arguments only when they are complete JSON. Anything else is shown as it is, on one line, and never guessed at:
// words inside a script must not pass for what the call does.

const LINE_MAX = 240;
const flat = (s: string): string => { const t = s.replace(/\s+/g, " ").trim(); return t.length > LINE_MAX ? `${t.slice(0, LINE_MAX - 1)}\u2026` : t; };
const record = (v: unknown): Record<string, unknown> | null => (v && typeof v === "object" && !Array.isArray(v) ? v as Record<string, unknown> : null);
const text = (v: unknown): string => (typeof v === "string" ? v : typeof record(v)?.__omp_fn === "string" ? String(record(v)!.__omp_fn) : "");

/** PURE: one line for an approval request's details (omp's argument text), "" when there are none. */
export function approvalLine(detail: string): string {
  const block = /(?:^|\n)Arguments:\n([\s\S]+)$/.exec(detail)?.[1];
  if (block === undefined) return flat(detail);
  let args: Record<string, unknown> | null = null;
  try { args = record(JSON.parse(block)); } catch { /* cut short, or not JSON */ }
  if (!args) return flat(block);
  const on = typeof args.name === "string" && args.name ? ` on ${args.name}` : "";
  // What the line does not show is named: a script or a file beside an address must not pass unseen.
  const withRest = (shown: readonly string[]): string => {
    const rest = Object.keys(args!).filter((k) => args![k] !== null && !["name", "i", ...shown].includes(k));
    return rest.length ? ` (with ${rest.join(", ")})` : "";
  };
  const steps = Array.isArray(args.chain) ? args.chain.map(record) : [];
  if (steps.length && steps.every((s) => typeof s?.method === "string")) {
    const first = steps.flatMap((s) => (Array.isArray(s!.args) ? s!.args : [])).map(text).find(Boolean) ?? "";
    return flat(`${steps.map((s) => s!.method).join(", ")}${on}${withRest(["chain"])}${first ? `: ${first}` : ""}`);
  }
  if (typeof args.action === "string") {
    const key = ["url", "fn", "code"].find((k) => text(args![k]));
    const what = key ? text(args[key]) : "";
    return flat(`${args.action}${on}${withRest(["action", ...(key ? [key] : [])])}${what ? `: ${what}` : ""}`);
  }
  return flat(Object.entries(args).map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`).join(", "));
}
