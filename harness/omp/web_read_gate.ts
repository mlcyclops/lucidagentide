// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/web_read_gate.ts - P-EGRESS.3 (ADR-0864): no tool call opens a web address before LUCID's rules said yes.
//
// Part of the security gate (security_extension.ts), so it stands in every omp LUCID starts and in every sub-agent of
// it: omp binds the parent's hooks to each child, and a child has no dialog of its own to ask with. The engine decides
// and shows the card in the chat or on the lane that owns the call. The block itself needs no answer from anywhere:
// whatever is not a clear yes stops the call here.

import { existsSync } from "node:fs";
import { join } from "node:path";
import { engineFetch } from "./engine_channel.ts";
import { followHops } from "./web_hops.ts";
import { type WebTarget, webTargets } from "./web_targets.ts";

/** The engine's route. Blank or absent: no engine runs, or it cannot answer while this agent runs. */
export const WEB_READ_ENV = "LUCID_WEB_READ_URL";
/** P-TUI.1 Addendum 2 (ADR-0868): "1" in an unattended session (`lucid tui` by default). There the gate never waits
 *  for a person: what LUCID's rules leave to a person is denied at once, with an audit event, and the reason names the
 *  host and how the owner allows it. Any other value (the desktop, `lucid tui --attended`) keeps the wait. */
export const UNATTENDED_ENV = "LUCID_WEB_UNATTENDED";
/** Longer than the engine leaves a card open (5 minutes), shorter than omp waits for a hook (acp_config.yml). */
const ANSWER_MS = 320_000;

export interface Block { block: true; reason: string }
interface Answer { allow: boolean; reason: string }
export interface Dialog { hasUI?: boolean; ui?: { confirm?(title: string, message: string): Promise<boolean> } }

async function askEngine(url: string, tool: string, targets: WebTarget[], env: Record<string, string | undefined>): Promise<Answer> {
  const init: RequestInit & { timeout: false } = {
    method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ target: env.LUCID_INTERJECT_TARGET?.trim() ?? "", tool, targets }),
    signal: AbortSignal.timeout(ANSWER_MS), timeout: false, // Bun ends a silent request after 5 minutes by itself
  };
  const res = await engineFetch(url, init, env);
  if (!res.ok) throw new Error(`the LUCID engine responded ${res.status}`);
  const body = await res.json() as { data?: { allow?: unknown; reason?: unknown } } | null;
  return { allow: body?.data?.allow === true, reason: typeof body?.data?.reason === "string" ? body.data.reason : "" };
}

/** LUCID's rule for a web address, for a session the engine does not decide for. */
async function localRule(): Promise<typeof import("../../desktop/web_read_policy.ts").webReadRule> {
  // Not a static import: it reads the settings when it loads, and a failure there must block one call, not keep the
  // security gate from loading.
  const { webReadRule } = await import("../../desktop/web_read_policy.ts");
  const { setSettingsDataRoot } = await import("../../desktop/settings_store.ts");
  const { herdDataRoot } = await import("../launcher/herd_cli.ts");
  // ADR-0837: the app keeps the settings (the CUI lockdown is one) in its data root, which an editor or a terminal does
  // not name. Where the app has not moved them yet, they are still in ~/.omp.
  const root = herdDataRoot(process.env);
  setSettingsDataRoot(existsSync(join(root, "lucid-gui.json")) ? root : "");
  return webReadRule;
}

/** Without an engine: the same rules, read here. What they leave to a person goes to omp's own dialog, if it has one. */
async function decideHere(targets: WebTarget[], ctx: Dialog | undefined): Promise<Answer> {
  const webReadRule = await localRule();
  for (const t of targets) {
    const rule = webReadRule(t, null, { project: process.cwd() });
    if (rule.verdict === "allow") continue;
    if (rule.verdict === "block") return { allow: false, reason: rule.reason };
    const yes = ctx?.hasUI === true && (await ctx.ui?.confirm?.("Open a website?", t.url)) === true;
    if (!yes) return { allow: false, reason: `${t.url.slice(0, 200)} is not on the user's list of allowed sites, and nobody allowed it` };
  }
  return { allow: true, reason: "" };
}

/** The reason a model gets for an address nobody may be asked about. Names the host and the owner's two ways to
 *  allow it, so the agent reports instead of retrying. */
export function unattendedReason(url: string): string {
  let host = url.slice(0, 200);
  try { host = new URL(url).hostname || host; } catch { /* the address itself, cut */ }
  return `${host} is not on the user's list of allowed sites, and this terminal session asks nobody (unattended). ` +
    `The owner can allow it by adding "${host}" to "allowHosts" in ~/.omp/lucid-egress.json, or start \`lucid tui --attended\` to be asked. ` +
    `Do not retry or look for another way to reach it; tell the user`;
}

/** Unattended: the same local rules as decideHere, and no person: "ask" is a deny, audited. Never reaches the engine
 *  or a dialog, so nothing waits. */
async function decideUnattended(tool: string, targets: WebTarget[]): Promise<Answer> {
  const webReadRule = await localRule();
  for (const t of targets) {
    const rule = webReadRule(t, null, { project: process.cwd() });
    if (rule.verdict === "allow") continue;
    const reason = rule.verdict === "block" ? rule.reason : unattendedReason(t.url);
    try {
      const { emitSecurityEvent } = await import("../../desktop/audit_export.ts");
      emitSecurityEvent({ category: "egress", type: "web_read_unattended", decision: "block", severity: "medium", tool, reason: `${t.url.slice(0, 200)}: ${rule.verdict === "block" ? rule.reason : "not allowed, nobody asked (unattended)"}` });
    } catch { /* auditing never turns a deny into an allow */ }
    return { allow: false, reason };
  }
  return { allow: true, reason: "" };
}

/** The block for a tool call that names a web address LUCID does not let through, else undefined. */
export async function webReadGate(tool: string, input: unknown, ctx?: Dialog, env: Record<string, string | undefined> = process.env): Promise<Block | undefined> {
  const targets = webTargets(tool, input);
  if (targets.length === 0) return undefined;
  const url = env[WEB_READ_ENV]?.trim();
  const unattended = env[UNATTENDED_ENV] === "1";
  const decide = async (which: WebTarget[]): Promise<Answer> => {
    try {
      return await (unattended ? decideUnattended(tool, which) : url ? askEngine(url, tool, which, env) : decideHere(which, ctx));
    } catch (e) {
      return { allow: false, reason: `LUCID's web rules could not be asked (${e instanceof Error ? e.message : String(e)})` };
    }
  };
  let answer = await decide(targets);
  for (const t of targets) {
    if (!answer.allow) break;
    if (!t.reader) continue;
    try {
      const stopped = await followHops(t.url, async (next) => {
        const a = await decide([{ ...t, url: next }]);
        return a.allow ? null : a.reason || "not allowed";
      });
      if (stopped !== null) answer = { allow: false, reason: stopped };
    } catch (e) {
      answer = { allow: false, reason: `${t.url.slice(0, 200)} could not be opened (${e instanceof Error ? e.message : String(e)})` };
    }
  }
  return answer.allow ? undefined : { block: true, reason: `Blocked by LUCID: ${answer.reason || "not allowed"}.` };
}
