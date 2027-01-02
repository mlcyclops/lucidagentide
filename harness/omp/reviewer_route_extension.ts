// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/reviewer_route_extension.ts - P-MODEL.14 (ADR-0839): a `reviewer` subagent runs on a different
// provider than the session that starts it, when the configured candidates allow it.
//
// WHY AN EXTENSION. `task.agentModelOverrides.reviewer` is one ordered candidate list for every session, so with
// "Astra, then Opus" an Astra session is reviewed by Astra. omp fires `before_subagent_spawn` in the parent
// session with the resolved candidates, and a handler may return them in another order: no omp fork (invariant 1).
//
// WHAT IT DOES. Candidates on the session's own provider move to the end; everything else keeps its order. It
// never adds or drops a candidate, so the own provider stays the fallback. Only a list of models the user set is
// reordered; without one, omp's built-in role list applies as before.
//
// POLICY. A candidate further down the list can be one an organization forbids, so the engine loads this
// extension only when neither AskSage lockdown nor a managed model restriction applies (acp_backend.ts
// reviewerRouteArgs).

import type { createAgentSession } from "@oh-my-pi/pi-coding-agent";

type SessionOpts = NonNullable<Parameters<typeof createAgentSession>[0]>;
type ExtensionFactory = NonNullable<SessionOpts["extensions"]>[number];

/** `patterns` with the entries on `provider` moved to the end, or null when that changes nothing. Pure. */
export function otherProviderFirst(patterns: readonly string[], provider: string): string[] | null {
  const own = (p: string): boolean => p.startsWith(`${provider}/`);
  const moved = [...patterns.filter((p) => !own(p)), ...patterns.filter(own)];
  return moved.some((p, i) => p !== patterns[i]) ? moved : null;
}

const reviewerRouteExtension: ExtensionFactory = (pi) => {
  pi.on("before_subagent_spawn", (event, ctx) => {
    // A role (omp's default `@slow`) is omp's ranking or P-MODEL.8's, not a list the user set for reviewers.
    if (event.agent !== "reviewer" || event.modelRole !== undefined || !ctx.model) return;
    const model = otherProviderFirst(event.patterns, ctx.model.provider);
    if (!model) return;
    return { model, note: `reviewer runs on another provider than this session (${ctx.model.provider})` };
  });
};

export default reviewerRouteExtension;
