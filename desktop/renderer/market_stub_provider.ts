// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/market_stub_provider.ts — P-KGMARKET.4 part 2 (ADR-0206): a DEV / OFFLINE entitlement
// provider so the whole sign-in → own → pull flow is exercisable WITHOUT a deployed Firebase/Stripe backend
// ("against stubs"). It implements the same `EntitlementProvider` seam as the real Firebase provider
// (P-KGMARKET.3), backed by an injected sign-in view (MarketAuth.getUser) plus a local "owned packs" ledger.
//
// NEVER shipped as the live provider in a real build: it is registered only when boot config says mode:"stub"
// (a developer opt-in). In dev, "checkout" grants the pack INSTANTLY (there is no real payment), which lets a
// demo prove the offline path end to end. It is still FAIL-CLOSED where it matters: signed out ⇒ nothing is
// entitled and nothing is granted, exactly like production. The download itself, when wired, still flows
// through the P-KGPACK.4 verify + re-scan import gate — a stub grants access, not trust.

import type { AuthState, Entitlement, GovAccessRequest, GovAccessStatus, PackLicensing } from "../../harness/market/entitlement.ts";
import type { CheckoutOptions, EntitlementProvider, RedeemResult } from "./market_gate.ts";
import { PATRON_PACK_ID, SPONSOR_CREDITS, SPONSOR_PACK_ID, SPONSOR_PICKS } from "./plugin_catalog.ts";

/** A tiny "which packs does this user own" ledger. In-memory by default; a real dev build could persist it. */
export interface StubLedger {
  owned(): string[];
  has(packId: string): boolean;
  grant(packId: string): void;
  revoke(packId: string): void;
}

/** An in-memory ledger, optionally seeded with already-owned pack ids. */
export function memoryLedger(seed: string[] = []): StubLedger {
  const set = new Set(seed);
  return {
    owned: () => [...set],
    has: (id) => set.has(id),
    grant: (id) => { if (id) set.add(id); },
    revoke: (id) => set.delete(id),
  };
}

export interface StubProviderOpts {
  /** Current sign-in state — normally `() => marketAuth.getUser()`. */
  getUser: () => AuthState;
  /** The owned-packs ledger (defaults to an empty in-memory one). */
  ledger?: StubLedger;
  /** Where a signed download would come from. Given the pack id, returns a URL the install path can fetch
   *  (e.g. a `file://` / http URL to a locally-exported `.lkgpack.zip`). Absent ⇒ no download in stub mode. */
  downloadUrlFor?: (packId: string) => string | null;
}

/** Build the DEV stub provider. Signed out ⇒ nothing entitled / no grant / no URL (fail-closed, same as prod).
 *  Signed in ⇒ `checkoutUrl` instantly grants the pack (dev has no real payment) and `entitlement` then reports
 *  it active, so `decidePackAction` advances signin → checkout → pull without any network. */
export function makeStubMarketProvider(opts: StubProviderOpts): EntitlementProvider {
  const ledger = opts.ledger ?? memoryLedger();
  const signedIn = () => opts.getUser().signedIn === true;
  let gov: GovAccessStatus = "none";
  // P-WORLDS.STORE1: the backend's world pack rules, offline. Patron Class covers every world; Sponsor grants
  // its 6 picks and banks SPONSOR_CREDITS credits, each one spent on a world the buyer does not own yet.
  const isWorld = (id: string) => id.startsWith("world-");
  const owns = (id: string) => ledger.has(id) || (isWorld(id) && ledger.has(PATRON_PACK_ID));
  let credits = SPONSOR_CREDITS;
  return {
    configured: () => true,
    auth: async () => opts.getUser(),
    entitlement: async (packId: string): Promise<Entitlement | null> =>
      signedIn() && owns(packId)
        ? { packId, state: "active", method: "card", ...(packId === SPONSOR_PACK_ID ? { creditsRemaining: credits } : {}) }
        : null,
    checkoutUrl: async (packId: string, _licensing: PackLicensing, co?: CheckoutOptions): Promise<string | null> => {
      if (!signedIn()) return null;      // must be signed in to buy — fail-closed
      if (packId === SPONSOR_PACK_ID) {
        // The backend refuses anything but exactly SPONSOR_PICKS distinct worlds the buyer does not own yet.
        const picks = co?.picks ?? [];
        const valid = !ledger.has(packId) && picks.length === SPONSOR_PICKS && new Set(picks).size === SPONSOR_PICKS
          && picks.every((id) => isWorld(id) && !owns(id));
        if (!valid) return null;
        for (const id of picks) ledger.grant(id);
        credits = SPONSOR_CREDITS;
      }
      ledger.grant(packId);              // DEV: a purchase completes instantly (no real Stripe)
      return null;                       // no external checkout page in stub mode
    },
    redeemWorldCredit: async (packId: string): Promise<RedeemResult> => {
      if (!signedIn()) return { ok: false, error: "Sign in to use a world credit." };
      if (!isWorld(packId)) return { ok: false, error: "Only a Lucid Agent World takes a world credit." };
      if (!ledger.has(SPONSOR_PACK_ID)) return { ok: false, error: "This account has no Sponsor world pack." };
      if (owns(packId)) return { ok: false, error: "This world is already yours." };
      if (credits <= 0) return { ok: false, error: "No world credits are left." };
      ledger.grant(packId);
      credits -= 1;
      return { ok: true, remaining: credits };
    },
    downloadUrl: async (packId: string): Promise<string | null> =>
      signedIn() && ledger.has(packId) ? (opts.downloadUrlFor?.(packId) ?? null) : null,
    // P-PLUGINS.5 (ADR-0465): the backend rule, offline. A .gov/.mil sign-in is approved on request; anyone else
    // waits as "pending" (in dev there is no owner to decide). Signed out: nothing, same as production.
    govAccess: async () => (signedIn() ? gov : "none"),
    requestGovAccess: async (req: GovAccessRequest): Promise<GovAccessStatus | null> => {
      if (!signedIn() || !req.organization.trim() || !req.role.trim()) return null;
      gov = /\.(gov|mil)$/i.test(opts.getUser().email ?? "") ? "approved" : "pending";
      return gov;
    },
    // ADR-0811: dev has no Stripe, so every price is unknown and cards show no number.
    prices: async () => ({}),
  };
}
