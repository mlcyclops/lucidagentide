// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// omp streams a provider's refusal (a bad key, a limit) as the reply's text and ends the turn like any other.
// Its session record says it was an error and with which HTTP status; the window must not call that turn done.

import { closeSync, fstatSync, openSync, readSync } from "node:fs";

const TAIL_BYTES = 256 * 1024;

export interface TurnError {
  status: number;
  message: string;
}

/** The error the last assistant message of `file` ended with, when that message is not older than `since`
 *  (epoch ms). Null for a normal reply and for a file that cannot be read. */
export function turnError(file: string, since: number): TurnError | null {
  let text: string;
  try {
    const fd = openSync(file, "r");
    try {
      const size = fstatSync(fd).size;
      const bytes = Buffer.alloc(Math.min(size, TAIL_BYTES));
      readSync(fd, bytes, 0, bytes.length, size - bytes.length);
      text = bytes.toString("utf8");
    } finally { closeSync(fd); }
  } catch { return null; }
  const lines = text.split("\n");
  for (let i = lines.length - 1; i >= 0; i--) {
    let message: { role?: string; stopReason?: string; errorStatus?: unknown; errorMessage?: unknown; timestamp?: unknown } | undefined;
    try { message = (JSON.parse(lines[i]!) as { message?: typeof message }).message; } catch { continue; }
    if (message?.role !== "assistant") continue;
    if (message.stopReason !== "error" || typeof message.errorStatus !== "number") return null;
    if (typeof message.timestamp === "number" && message.timestamp < since) return null;
    return { status: message.errorStatus, message: String(message.errorMessage ?? "").slice(0, 200) };
  }
  return null;
}

/** Why a prompt on `model` must not be sent: accounts are saved for its provider, but none is in use and no key
 *  is set (the one in use was removed). The request would leave with no credential. In doubt it is sent.
 *  A provider with `fields` signs in without the key slot too (access keys, a profile, a service account, the
 *  machine's own identity), and only its own service can tell. `signedIn` says whether omp has a credential of its
 *  own for one of these provider ids; it is asked last. */
export async function noAccountInUse(
  model: string,
  providers: readonly { id: string; name: string; env?: string; oauthId?: string; fields?: readonly unknown[] }[],
  accounts: Record<string, readonly { active: boolean }[]>,
  env: Record<string, string | undefined>,
  signedIn: (ids: string[]) => Promise<boolean>,
): Promise<string | undefined> {
  const of = model.split("/")[0];
  const prov = providers.find((p) => p.id === of || p.oauthId === of);
  if (!prov || prov.fields?.length) return undefined;
  const list = accounts[prov.id];
  if (!list?.length || list.some((a) => a.active) || (prov.env && env[prov.env])) return undefined;
  if (await signedIn(prov.oauthId ? [prov.id, prov.oauthId] : [prov.id]).catch(() => true)) return undefined;
  return `No ${prov.name} account is in use. Pick one in Providers, then send again.`;
}
