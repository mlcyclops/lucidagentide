// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/web_read_policy.ts - P-EGRESS.3 (ADR-0864): may the agent open this web address without its browser?
//
// The same standing choices as for the browser (egress_policy.ts) and the same CUI lockdown. The engine asks this for
// the main session and for lanes; omp's own process asks it only where no engine runs (an editor, the terminal, a
// built agent).

import type { WebTarget } from "../harness/omp/web_targets.ts";
import { type EgressContext, type EgressDecision, egressDecisionDetailed } from "./egress_policy.ts";
import { enclaveHostSet, httpHost, lockdownEgressExempt } from "./lockdown_route.ts";
import { managedAsksageOnly } from "./managed_config.ts";
import { asksageOnly, listLocalProviders, sessionMode } from "./settings_store.ts";

export type WebRule = { verdict: "allow" | "ask"; decision: EgressDecision } | { verdict: "block"; reason: string };
export interface WebAnswer { allow: boolean; reason: string; /** Every site is open: it does not matter where this one leads. */ anySite?: boolean }

/** CUI lockdown is on and this session is not marked as a search session (an unknown one counts as CUI). */
export function cuiLocked(sessionId: string | null): boolean {
  return (asksageOnly() || managedAsksageOnly()) && sessionMode(sessionId ?? "") === "cui";
}

/** Whether lockdown keeps this session from `target` (anything but this machine and the user's enclave hosts). */
export function lockdownBlocks(target: string | null, sessionId: string | null): boolean {
  return cuiLocked(sessionId) && !lockdownEgressExempt(target, enclaveHostSet(listLocalProviders(), managedAsksageOnly()));
}

export function webReadRule(target: WebTarget, sessionId: string | null, ctx: EgressContext): WebRule {
  if (!httpHost(target.url)) return { verdict: "block", reason: `${target.url.slice(0, 200)} is not a valid web address` };
  if (lockdownBlocks(target.url, sessionId)) return { verdict: "block", reason: "CUI lockdown is on and this is a CUI session, so nothing on the public web may be opened. Do not look for another way; tell the user" };
  if (!target.direct && cuiLocked(sessionId)) return { verdict: "block", reason: "under CUI lockdown a page on this machine or an enclave host is read with :raw at the end of its address, because the normal reader may pass the address on to a public service" };
  const decision = egressDecisionDetailed(target.url, ctx);
  return { verdict: decision.verdict === "allow" ? "allow" : "ask", decision };
}

/** One conversation's web reads. Questions come one at a time, and each is checked again when its turn comes: "always
 *  allow this site" then answers those behind it. An address the user allowed stays allowed until `clear()`, so the
 *  next lines of the same page do not ask again. */
export class WebReads {
  readonly #allowed = new Set<string>();
  #last: Promise<unknown> = Promise.resolve();

  clear(): void { this.#allowed.clear(); }

  /** All of `targets` or none. `ask` answers true only for a person's yes. */
  async decide(targets: readonly WebTarget[], rule: (t: WebTarget) => WebRule, ask: (t: WebTarget) => Promise<boolean>, signal?: AbortSignal): Promise<WebAnswer> {
    for (const t of targets) {
      const settled = (): WebAnswer | null => {
        const r = rule(t);
        if (r.verdict === "block") return { allow: false, reason: r.reason };
        return r.verdict === "allow" || this.#allowed.has(t.url) ? { allow: true, reason: "" } : null;
      };
      let answer = settled();
      if (!answer) {
        const turn = this.#last.then(async (): Promise<WebAnswer> => {
          if (signal?.aborted) return { allow: false, reason: "the call was given up before anybody answered" };
          const now = settled();
          if (now) return now;
          if (!(await ask(t))) return { allow: false, reason: `opening ${t.url.slice(0, 200)} was not allowed. Go on without it, or ask the user` };
          this.#allowed.add(t.url);
          return { allow: true, reason: "" };
        });
        this.#last = turn.catch(() => {});
        answer = await turn;
      }
      if (!answer.allow) return answer;
    }
    return { allow: true, reason: "" };
  }
}

/** The targets of a request body, or null when it is not one. */
export function parseWebTargets(raw: unknown): WebTarget[] | null {
  if (!Array.isArray(raw) || raw.length === 0 || raw.length > 100) return null;
  const out: WebTarget[] = [];
  for (const t of raw) {
    if (!t || typeof t !== "object" || !("url" in t) || typeof t.url !== "string") return null;
    out.push({ url: t.url, direct: "direct" in t && t.direct === true, reader: "reader" in t && t.reader === true });
  }
  return out;
}
