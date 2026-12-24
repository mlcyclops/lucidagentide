// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/env_name_policy.ts
//
// Wave B security review SECRET-INTAKE-ENVNAME-UNRESTRICTED: the ONE rule for which environment variable
// names a vault secret may take. Every path that turns a vault entry into an environment variable asks
// here: the agent's request_secret (secret_intake.ts parseSecretRequest), the .env import
// (vault_env_import.ts), the workspace session overlay (workspaceSecretEnv), and every engine-side
// `key:<ENV>` refresh (vault_routes.ts afterWrite, the backup restore, the destination pull).
//
// A RESERVED name (env_name_reserved.ts, ADR-0849) steers the process itself, the agent runtime, the
// network path or LUCID: setting it would change what runs or where traffic goes, not what a program can
// reach. Matched case-insensitively (Windows env names are).
//
// The only exception is a name the user configures in Settings > Providers (a provider's key or one of its
// extra fields, e.g. AZURE_OPENAI_BASE_URL or NODE_EXTRA_CA_CERTS): the user typed it there, so the
// engine-side refresh of that `key:<ENV>` slot keeps working. Neither an agent request nor a `.env`
// import can create one of those under a reserved name: an agent may hold a global `key:<ENV>` only for a
// provider's primary key env, and a workspace secret never takes a reserved name.

import { GATEWAY, MAJORS, OTHERS } from "./auth_status.ts";
import { isEnvName } from "./engine_vault.ts";
import { isReservedEnvName, workspaceNameState } from "./env_name_reserved.ts";
import { keyEnvNames, putKeyEnv } from "./settings_store.ts";
import { vaultGet, vaultList } from "./vault_store.ts";

/** The provider key slots (`key:<ENV>`): the primary key env of every provider Settings lists. The only
 *  names an agent's request_secret may store as a global (every workspace) env secret. */
export function providerKeyEnvs(): Set<string> {
  return new Set([...GATEWAY, ...MAJORS, ...OTHERS].map((p) => p.env).filter((e) => !!e));
}

/** Every env name Settings > Providers configures: the primary keys plus each provider's extra fields. */
export function providerConfigEnvs(): Set<string> {
  const out = providerKeyEnvs();
  for (const p of [...GATEWAY, ...MAJORS, ...OTHERS]) for (const f of p.fields ?? []) if (f.env) out.add(f.env);
  return out;
}

/** May the engine put the vault's `key:<name>` value into its own process.env (which every later child
 *  inherits)? A valid name that is not reserved, or one Settings > Providers configures. */
export function mayHoldGlobalEnv(name: string): boolean {
  return isEnvName(name) && (!isReservedEnvName(name) || providerConfigEnvs().has(name));
}

/** ADR-0849: the three groups for the global slot (`key:<name>`). A name Settings > Providers configures
 *  is "in"; otherwise as for a workspace: reserved "out", credential-shaped "in", any other name after the
 *  user's "sessions" answer (a name typed in LUCID's own Settings is answered when it is saved). */
export function globalNameState(name: string, answer?: string): "in" | "out" | "ask" {
  if (!isEnvName(name)) return "out";
  if (providerConfigEnvs().has(name)) return "in";
  return workspaceNameState(name, answer);
}

/** The vault's global `key:<ENV>` entries by state, from metadata only (never a value). */
export function globalEnvStates(): Map<string, { ref: string; state: "in" | "out" | "ask" }> {
  const out = new Map<string, { ref: string; state: "in" | "out" | "ask" }>();
  for (const m of vaultList()) {
    if (!m.ref.startsWith("key:")) continue;
    const name = m.ref.slice(4);
    out.set(name, { ref: m.ref, state: globalNameState(name, m.nameAnswer) });
  }
  return out;
}

/** May the engine put `name` into its own process.env now (which every later child inherits)? A name the
 *  vault holds follows its state; a key held only in the settings file (the vault unusable) follows the
 *  groups without an answer. */
export function mayUseGlobalEnv(name: string, states = globalEnvStates()): boolean {
  return (states.get(name)?.state ?? globalNameState(name)) === "in";
}

/** Bring process.env in line with the vault for each settings-style `key:<ENV>` ref among `refs` (after a
 *  vault write, an answer, a restore or a pull). A name that may be used now is set to the vault's value.
 *  Otherwise the name is deleted when its value is one this engine put there, or when the vault no longer
 *  holds it and the name is not reserved (a removed entry has no answer left). A value the engine was
 *  started with under a name that may not be used is left as it is. */
export function syncGlobalEnv(refs: Iterable<string>): void {
  const states = globalEnvStates(); // one vault read for all refs
  const ours = new Set(keyEnvNames());
  for (const ref of refs) {
    if (!ref.startsWith("key:")) continue;
    const name = ref.slice(4);
    const v = vaultGet(ref);
    if (v && mayUseGlobalEnv(name, states)) putKeyEnv(name, v);
    else if (ours.has(name) || (!v && mayHoldGlobalEnv(name))) delete process.env[name];
  }
}

/** May a workspace-scoped secret (`ws:`) be injected into a session's env under `name`? */
export function mayHoldWorkspaceEnv(name: string): boolean {
  return isEnvName(name) && !isReservedEnvName(name);
}
