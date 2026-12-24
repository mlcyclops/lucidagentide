// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/clone_token_host.ts
//
// P-FLEET.L21 (ADR-0846): a token typed in a clone form belongs to the https host that was in the address
// field when it was typed (host means host and port, lower case). Pure, no DOM: the forms keep the state
// and call these on every token keystroke, every address change and on submit.

export type TokenState = { token: string; host: string | null };

/** The https host[:port] of an address, lower case; null for ssh, a bad address or none. */
export function tokenHost(address: string): string | null {
  const h = webHost(address);
  return h && h.https ? h.host : null;
}

/** The http(s) host[:port] of an address, lower case, and whether it is https; null for anything else. */
function webHost(address: string): { host: string; https: boolean } | null {
  try {
    const u = new URL(String(address ?? "").trim());
    return /^https?:$/.test(u.protocol) && u.host ? { host: u.host.toLowerCase(), https: u.protocol === "https:" } : null;
  } catch { return null; }
}

/** While the address is being typed a host counts only once "/" and at least one more character follow it. */
function typedHost(address: string): string | null {
  return /^https?:\/\/[^/]+\/./i.test(String(address ?? "").trim()) ? webHost(address)?.host ?? null : null;
}

/** An address that names no host at all: empty, or an ssh remote. */
function noHost(address: string): boolean {
  const a = String(address ?? "").trim();
  return !a || /^(ssh:\/\/|[^/:]+@[^/:]+:)/i.test(a);
}

/** A keystroke in the token field: the address is not being typed then, so the host shown counts as it is. */
export function onTokenTyped(state: TokenState, token: string, address: string): TokenState {
  if (!token) return { token: "", host: null };
  const shown = webHost(address)?.host ?? null;
  // Typed beside another host than the one it is bound to (the address moved without an input event): start over.
  if (state.host && shown && shown !== state.host) return { token: "", host: null };
  return { token, host: state.host ?? shown };
}

export const cleared = (host: string): string => `Token cleared: it was typed for ${host}.`;

export function onAddressChanged(state: TokenState, address: string): { state: TokenState; note: string } {
  if (!state.token) return { state: { token: "", host: null }, note: "" };
  const host = typedHost(address);
  if (state.host === null) return { state: host ? { token: state.token, host } : state, note: "" };
  if (host === state.host || (!host && !noHost(address))) return { state, note: "" };
  return { state: { token: "", host: null }, note: cleared(state.host) };
}

/** The forms keep the state on the token input itself: its value and `data-pat-host`. */
type TokenInput = { value: string; dataset: Record<string, string | undefined> };
export function readTokenState(input: TokenInput): TokenState {
  return { token: input.value, host: input.dataset.patHost || null };
}
export function writeTokenState(input: TokenInput, state: TokenState): void {
  input.value = state.token;
  if (state.host) input.dataset.patHost = state.host;
  else delete input.dataset.patHost;
}

export function tokenForSubmit(state: TokenState, address: string): { pat?: string; patHost?: string; note: string } {
  if (!state.token) return { note: "" };
  const web = webHost(address);
  if (state.host && web?.host !== state.host) return { note: cleared(state.host) };
  if (!web) return { note: "" }; // ssh: keys, never a token
  if (!web.https) return { note: `Tokens are sent only over https, so it was not sent to ${web.host}.` };
  return { pat: state.token, patHost: web.host, note: "" };
}
