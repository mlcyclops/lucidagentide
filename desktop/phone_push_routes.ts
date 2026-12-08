// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/phone_push_routes.ts - P-PWAPUSH.1 (ADR-0793): the paired phones over HTTP, for Settings -> Notifications.
//
//   GET  /api/phone-push                    -> { phones: [{ guest, devices: [{ device, addedAt }] }], blocked }
//        (`blocked`: why policy keeps phone push off, ADR-0804, or null)
//   POST /api/phone-push/revoke { guest }   -> { revoked, phones }
//
// UI token only, header only, like attention_routes.ts: neither path is in dev.ts AGENT_ROUTES or QUERY_TOKEN_ROUTES,
// so an agent can neither list who gets the user's phone notices nor change it. Endpoints and keys never leave the
// engine: the view names the guest and its device labels only.

import type { PairedPhoneView } from "./phone_push.ts";
import { tokenValid } from "./origin_guard.ts";
import { featureVerdict, livePolicyContext } from "./regulated_policy.ts";

export const PHONE_PUSH_ROUTES: readonly string[] = ["/api/phone-push", "/api/phone-push/revoke"];
const MAX_BODY = 2 * 1024;

export interface PhonePushRouteCtx {
  uiToken: string;
  push: { phones(): PairedPhoneView[]; revoke(guest: string): boolean };
  /** ADR-0804: why phone push is off by policy, or null. Default: the live phonePush verdict (pure, not audited: a
   *  Settings look is not a send). */
  blocked?: () => string | null;
}

function liveBlocked(): string | null {
  const v = featureVerdict("phonePush", livePolicyContext());
  return v.allowed ? null : v.reason;
}

const reply = (status: number, body: unknown): Response =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });
const fail = (status: number, error: string): Response => reply(status, { ok: false, error });

/** Dispatch the phone push routes. Null for any other path. */
export async function handlePhonePushRoutes(req: Request, p: string, ctx: PhonePushRouteCtx): Promise<Response | null> {
  if (!PHONE_PUSH_ROUTES.includes(p)) return null;
  if (!tokenValid(req.headers.get("x-lucid-token"), ctx.uiToken)) return fail(403, "forbidden");
  if (p === "/api/phone-push") {
    if (req.method !== "GET") return fail(405, "method not allowed");
    let blocked: string | null;
    try { blocked = (ctx.blocked ?? liveBlocked)(); } catch { blocked = "Phone push is off: the desktop could not read its security policy."; }
    return reply(200, { ok: true, data: { phones: ctx.push.phones(), blocked } });
  }
  if (req.method !== "POST") return fail(405, "method not allowed");
  const text = await req.text().catch(() => "");
  let b: unknown = null;
  if (text.length <= MAX_BODY) { try { b = JSON.parse(text); } catch { b = null; } }
  const guest = b && typeof b === "object" && "guest" in b ? b.guest : undefined;
  if (typeof guest !== "string" || !guest || guest.length > 64) return fail(400, "name the guest to remove");
  let revoked: boolean;
  try { revoked = ctx.push.revoke(guest); } catch { return fail(500, "the OS key vault refused the change"); }
  return reply(200, { ok: true, data: { revoked, phones: ctx.push.phones() } });
}
