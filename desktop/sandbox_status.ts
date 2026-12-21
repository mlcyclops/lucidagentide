// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/sandbox_status.ts — P-SANDBOX.5 (ADR-0169): the live runtime-sandbox status for the Security panel.
//
// P-SANDBOX.1-.4 built the runtime execution boundary (bwrap / Seatbelt / disclosed passthrough), the
// mediated-egress proxy, and its audit trail — all correct, but INVISIBLE to the user: nothing in the
// Security panel said whether THIS session's exec is actually runtime-isolated, or what subprocess
// reach-outs the proxy refused. This module is the small GUI-owned store that makes it visible:
//
//   - `setSandboxState` is called by the omp spawn (acp_backend.resolveSandboxPlan) with the resolved
//     backend + isolation + disclosure + managed-block + mediated-proxy state for the current session.
//   - `recordEgressBlockView` is called by the egress audit sink (egress_audit.ts) for each DISTINCT
//     blocked subprocess reach-out (already host-deduped upstream), kept in a bounded ring.
//   - `sandboxStatus()` is merged into `/api/security` so `securityHtml` can render the "Runtime sandbox"
//     section (desktop/renderer/sandbox_panel.ts).
//
// Metadata only (invariant: never raw scanned content) — a backend name, a boolean, a host, a reason.

import type { SandboxFallback } from "../harness/runs/sandbox_exec.ts";

/** P-MXC.1 (ADR-0441): `mxc` is the Microsoft eXecution Container executor on Windows. */
export type SandboxBackendName = "bwrap" | "seatbelt" | "appcontainer" | "mxc" | "noop";

/** The resolved runtime-sandbox posture for the current omp session. `backend` is null only when the
 *  resolution REFUSED (managed require-isolation with no backend) — then `execBlocked` carries why. */
export interface SandboxState {
  backend: SandboxBackendName | null;
  /** P-MXC.1: MXC's isolation tier when `backend === "mxc"` (`base-container` is the kernel tier on
   *  Windows 11 24H2+, `appcontainer-dacl` the AppContainer fallback every Windows 10 host gets). */
  tier?: "base-container" | "appcontainer-bfs" | "appcontainer-dacl";
  /** true ⇒ real OS-level containment (bwrap/Seatbelt); false ⇒ disclosed passthrough or blocked. */
  isolated: boolean;
  /** true ⇒ the disclosed, un-isolated passthrough is in use (the loud "not runtime-isolated" state). */
  disclosed: boolean;
  platform: string;
  /** Non-null ⇒ exec is fail-closed BLOCKED for this session, and why (managed policy requires isolation and
   *  none is available, or verified user folders need a container the agent could not start in, ADR-0827). */
  execBlocked: string | null;
  /** true ⇒ subprocess egress is routed through the mediated loopback proxy this session (ADR-0166). */
  proxied: boolean;
  /** ISO timestamp of when this state was resolved. */
  at: string;
  /** P-SANDBOX.WIN1 (ADR-0658): on a disclosed Windows passthrough, why each container runtime was not
   *  used, headline first (the panel states the first one). Absent ⇒ cause unknown, generic disclosure. */
  fallback?: SandboxFallback[];
}

/** One blocked subprocess reach-out, as shown in the panel (already host-deduped by the audit sink). */
export interface EgressBlockView {
  host: string;
  channel: string; // "dns" | "connect"
  type: string; // dns_query_blocked | subprocess_egress_blocked
  reason: string;
  at: string; // ISO
}

export interface SandboxStatus {
  state: SandboxState | null;
  egressBlocks: EgressBlockView[];
}

const MAX_EGRESS = 50; // a bounded ring — the audit sink dedupes by host, so this is per-host, not per-call.

let current: SandboxState | null = null;
const blocks: EgressBlockView[] = [];

/** Record the runtime-sandbox posture resolved at the omp spawn. Overwrites the prior state (a respawn
 *  re-resolves), so the panel always reflects the LIVE session. */
export function setSandboxState(s: SandboxState): void {
  current = s;
}

/** ADR-0827: the posture of an agent refused because verified user folders need a container it could not
 *  start in. `execBlocked` names the folders and the way out, for the panel and the start error alike. */
export function folderGrantRefusal(folders: readonly string[], reason: string, platform: string, at: string): SandboxState {
  const execBlocked = `folder grants require isolation, but ${reason}. Revoke ${folders.join(", ")} in Security to start.`;
  return { backend: null, isolated: false, disclosed: false, platform, execBlocked, proxied: false, at };
}

/** One runtime-probe verdict per `key`, run once and shared. ADR-0827: with `keepFailure` false (a start that
 *  carries the user's folders, which a failed probe refuses) a failed verdict leaves the cache before any caller
 *  sees it, so the next start probes again: a probe can fail once and pass on retry. */
export function cachedProbeVerdict<V extends { ok: boolean }>(cache: Map<string, Promise<V>>, key: string, probe: () => Promise<V>, keepFailure: boolean): Promise<V> {
  const hit = cache.get(key);
  if (hit) return hit;
  const p = probe();
  cache.set(key, p);
  if (!keepFailure) void p.then((v) => { if (!v.ok && cache.get(key) === p) cache.delete(key); });
  return p;
}

/** Append a blocked subprocess reach-out (newest first), bounded. Callers already host-dedupe upstream. */
export function recordEgressBlockView(b: EgressBlockView): void {
  blocks.unshift(b);
  while (blocks.length > MAX_EGRESS) blocks.pop();
}

/** The snapshot merged into `/api/security`. A COPY of the ring so callers can't mutate the store. */
export function sandboxStatus(): SandboxStatus {
  return { state: current, egressBlocks: [...blocks] };
}

/** Clear the store (tests, and a full teardown). */
export function resetSandboxStatus(): void {
  current = null;
  blocks.length = 0;
}
