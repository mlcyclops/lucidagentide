// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/child_env.ts - ADR-0804: the environment LUCID gives a program the user's repository or settings supply
// (a repository's git hooks, through host_git.ts): the engine's own minus LUCID's tokens
// and switches and every provider key, so a hook an agent wrote cannot read a model key out of its environment.

import { providerConfigEnvs } from "./env_name_policy.ts";
import { load as loadSettings } from "./settings_store.ts";

/** Prefixes no such program inherits: LUCID's own tokens, ready URLs and switches, and its agent runtime's. */
const SCRUB_PREFIX = /^(LUCID_|OMP_|PI_|ASKSAGE_)/i;
/** Process switches the engine runs under that would break a program it starts (an Electron app run as Node). */
const SCRUB_EXACT: Readonly<Record<string, true>> = { electron_run_as_node: true, electron_no_attach_console: true };
/** A credential by its shape, also when LUCID does not list that provider: an API key, and (review of #868, N1) any
 *  token, secret, password or access key, so GITHUB_TOKEN, GH_TOKEN, HF_TOKEN, AWS_SECRET_ACCESS_KEY,
 *  AWS_SESSION_TOKEN and the like never reach a repository hook an agent can write. */
const KEY_SHAPE = /(_API_KEY|_TOKEN|_SECRET|_SECRET_KEY|_PASSWORD|_ACCESS_KEY|_ACCESS_KEY_ID)$/i;

/** PURE: `src` minus the LUCID prefixes, the exact switches, anything shaped like a credential and every name in
 *  `providerNames` (any case). `keep` names variables the caller set on purpose and that survive the scrub. */
export function scrubChildEnv(src: Readonly<Record<string, string | undefined>>, providerNames: Iterable<string>, keep: Iterable<string> = []): Record<string, string> {
  const drop = new Set<string>([...providerNames].map((n) => n.toLowerCase()));
  const kept = new Set<string>([...keep].map((n) => n.toLowerCase()));
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(src)) {
    if (v === undefined) continue;
    const lower = k.toLowerCase();
    if (!kept.has(lower) && (SCRUB_PREFIX.test(k) || SCRUB_EXACT[lower] === true || KEY_SHAPE.test(k) || drop.has(lower))) continue;
    out[k] = v;
  }
  return out;
}

/** How long a read of the provider names is reused: host git runs several calls per action, and reading them loads
 *  the settings. A key saved within this window is still scrubbed by its `_API_KEY` shape. */
const NAMES_TTL_MS = 5_000;
let names: { at: number; list: string[] } | null = null;

/** The env names Settings > Providers configures and the keys the user saved. */
export function liveProviderNames(now: number = Date.now()): string[] {
  if (!names || now - names.at > NAMES_TTL_MS) names = { at: now, list: [...providerConfigEnvs(), ...Object.keys(loadSettings().keys ?? {})] };
  return names.list;
}
