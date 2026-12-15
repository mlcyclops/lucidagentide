// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/plugin_catalog.test.ts - P-PLUGINS.1 (ADR-0461/0463/0465): the catalog invariants that money
// and access depend on, and the premium card state machine.

import { describe, expect, test } from "bun:test";
import { existsSync } from "node:fs";
import { join } from "node:path";
import {
  FREE_PLUGINS, PATRON_PACK_ID, PREMIUM_PLUGINS, SPONSOR_PACK_ID, WORLDS_GROUP, WORLD_PACKS_GROUP, addonActionLabel, cardActionLabel, decideAddonAction, decideCardAction,
  formatPrice, isBundle, isNewerVersion, isWorldPlugin, ownedPackMeta, parseCageOrUei, parseStorePrices, sponsorCredits,
  parseTierPref, priceLabel, provenanceChip, sortFree, storeInstalledVersion, type AddonFacts, type CardFacts, type InstalledFacts, type PremiumPlugin, type SoldPlugin,
  type StorePrice,
} from "./plugin_catalog.ts";
import type { Entitlement, GovAccessStatus } from "../../harness/market/entitlement.ts";

const NOW = "2026-10-31T12:00:00.000Z";
/** v2.7.2-beta.7 released the thirty state worlds (ADR-0738): no world is Coming next release now. */
const COMING_WORLDS: string[] = [];
const ALL_WORLDS = [
  "world-alabama", "world-arizona", "world-arkansas", "world-baseball", "world-basketball", "world-boot-camp", "world-bowling",
  "world-california", "world-chef-showdown", "world-christmas", "world-circus", "world-colorado", "world-connecticut",
  "world-construction", "world-cyber-ops", "world-dog-show", "world-esports", "world-extreme-sports", "world-farm",
  "world-field-exercise", "world-figure-skating", "world-flight-deck", "world-flight-line", "world-florida", "world-football",
  "world-georgia", "world-golf", "world-grand-prix", "world-hockey", "world-horse-racing", "world-hospital", "world-illinois",
  "world-indiana", "world-iowa", "world-kentucky", "world-louisiana", "world-magic-show", "world-maryland", "world-massachusetts",
  "world-michigan", "world-minnesota", "world-missouri", "world-nevada", "world-new-jersey", "world-new-york", "world-north-carolina",
  "world-ohio", "world-oklahoma", "world-orbital-ops", "world-oregon", "world-pennsylvania", "world-sea-rescue", "world-soccer",
  "world-south-carolina", "world-special-operations", "world-st-patricks", "world-summer-games", "world-swim-dive",
  "world-talent-show", "world-tennessee", "world-tennis", "world-texas", "world-university", "world-utah", "world-valentines",
  "world-virginia", "world-washington", "world-wave-riders", "world-winter-games", "world-wisconsin",
];
/** ADR-0811: fixture store prices. Obviously fake amounts: test data, not the price list (that lives in the add-on repo). */
const ONE_TIME: StorePrice = { cents: 1234, currency: "usd", interval: null };
const MONTHLY: StorePrice = { cents: 567, currency: "usd", interval: "month" };
const YEARLY: StorePrice = { cents: 89000, currency: "usd", interval: "year" };
const facts = (over: Partial<CardFacts> = {}): CardFacts =>
  ({ signedIn: true, entitlement: null, gov: "none", installedVersion: null, busy: false, nowIso: NOW, ...over });
const owned = (over: Partial<Entitlement> = {}): Entitlement => ({ packId: "x", state: "active", method: "card", ...over });
const GOV: GovAccessStatus[] = ["none", "pending", "approved", "declined"];

/** Every combination of the facts a card can see, for the "no fact can ever ..." invariants. */
function* everyFacts(): Generator<CardFacts> {
  for (const signedIn of [false, true])
    for (const entitlement of [null, owned(), owned({ state: "expired" }), owned({ latestVersion: "9.0.0" })])
      for (const gov of GOV)
        for (const installedVersion of [null, "1.0.0"])
          for (const busy of [false, true]) yield facts({ signedIn, entitlement, gov, installedVersion, busy });
}

// The PLUGINS-CONTRACT catalog table, verbatim: id -> section, and the Stripe lookup key or null for a link-out.
const CONTRACT: Record<string, { section: "civilian" | "government"; lookupKey: string | null }> = {
  pathfinder: { section: "civilian", lookupKey: "PLG-PATHFINDER-OTF" },
  myhome: { section: "civilian", lookupKey: "PLG-MYHOME-OTF" },
  agentictrade187: { section: "civilian", lookupKey: "PLG-AT187-OTF" },
  homeschooltutor: { section: "civilian", lookupKey: "PLG-HST-OTF" },
  "tactical-genai-trainer": { section: "civilian", lookupKey: "PLG-TGT-MO" }, // P-PLUGINS.PREMIUM2 (ADR-0699): monthly
  "lucid-meeting-hub": { section: "civilian", lookupKey: "PLG-MEETHUB-MO" },
  // ADR-0505: listed Coming soon; the entitlements catalog gains this key when the signed build is on sale.
  "remote-spokes": { section: "civilian", lookupKey: "PLG-REMOTESPOKES-OTF" },
  "rapid-survey": { section: "government", lookupKey: "PLG-RAPID-OTF" },
  "quantum-cloak": { section: "government", lookupKey: "PLG-QCLOAK-OTF" },
  // ADR-0648: the Lucid Agent Worlds.
  "world-christmas": { section: "civilian", lookupKey: "PLG-WORLD-CHRISTMAS-OTF" },
  "world-valentines": { section: "civilian", lookupKey: "PLG-WORLD-VALENTINES-OTF" },
  "world-football": { section: "civilian", lookupKey: "PLG-WORLD-FOOTBALL-OTF" },
  "world-st-patricks": { section: "civilian", lookupKey: "PLG-WORLD-STPATRICKS-OTF" },
  "world-soccer": { section: "civilian", lookupKey: "PLG-WORLD-SOCCER-OTF" },
  "world-baseball": { section: "civilian", lookupKey: "PLG-WORLD-BASEBALL-OTF" },
  "world-basketball": { section: "civilian", lookupKey: "PLG-WORLD-BASKETBALL-OTF" },
  "world-hockey": { section: "civilian", lookupKey: "PLG-WORLD-HOCKEY-OTF" },
  "world-winter-games": { section: "civilian", lookupKey: "PLG-WORLD-WINTERGAMES-OTF" },
  "world-summer-games": { section: "civilian", lookupKey: "PLG-WORLD-SUMMERGAMES-OTF" },
  "world-golf": { section: "civilian", lookupKey: "PLG-WORLD-GOLF-OTF" },
  "world-tennis": { section: "civilian", lookupKey: "PLG-WORLD-TENNIS-OTF" },
  "world-horse-racing": { section: "civilian", lookupKey: "PLG-WORLD-HORSERACING-OTF" },
  "world-esports": { section: "civilian", lookupKey: "PLG-WORLD-ESPORTS-OTF" },
  "world-dog-show": { section: "civilian", lookupKey: "PLG-WORLD-DOGSHOW-OTF" },
  "world-farm": { section: "civilian", lookupKey: "PLG-WORLD-FARM-OTF" },
  "world-talent-show": { section: "civilian", lookupKey: "PLG-WORLD-TALENTSHOW-OTF" },
  "world-circus": { section: "civilian", lookupKey: "PLG-WORLD-CIRCUS-OTF" },
  "world-magic-show": { section: "civilian", lookupKey: "PLG-WORLD-MAGICSHOW-OTF" },
  "world-chef-showdown": { section: "civilian", lookupKey: "PLG-WORLD-CHEFSHOWDOWN-OTF" },
  "world-hospital": { section: "civilian", lookupKey: "PLG-WORLD-HOSPITAL-OTF" },
  "world-university": { section: "civilian", lookupKey: "PLG-WORLD-UNIVERSITY-OTF" },
  "world-construction": { section: "civilian", lookupKey: "PLG-WORLD-CONSTRUCTION-OTF" },
  "world-grand-prix": { section: "civilian", lookupKey: "PLG-WORLD-GRANDPRIX-OTF" },
  "world-bowling": { section: "civilian", lookupKey: "PLG-WORLD-BOWLING-OTF" },
  "world-figure-skating": { section: "civilian", lookupKey: "PLG-WORLD-FIGURESKATING-OTF" },
  "world-extreme-sports": { section: "civilian", lookupKey: "PLG-WORLD-EXTREMESPORTS-OTF" },
  "world-wave-riders": { section: "civilian", lookupKey: "PLG-WORLD-WAVERIDERS-OTF" },
  "world-swim-dive": { section: "civilian", lookupKey: "PLG-WORLD-SWIMDIVE-OTF" },
  // P-WORLDS.2 (ADR-0679): the service-themed and state worlds, named for the scene.
  "world-field-exercise": { section: "civilian", lookupKey: "PLG-WORLD-FIELDEXERCISE-OTF" },
  "world-flight-deck": { section: "civilian", lookupKey: "PLG-WORLD-FLIGHTDECK-OTF" },
  "world-flight-line": { section: "civilian", lookupKey: "PLG-WORLD-FLIGHTLINE-OTF" },
  "world-boot-camp": { section: "civilian", lookupKey: "PLG-WORLD-BOOTCAMP-OTF" },
  "world-sea-rescue": { section: "civilian", lookupKey: "PLG-WORLD-SEARESCUE-OTF" },
  "world-orbital-ops": { section: "civilian", lookupKey: "PLG-WORLD-ORBITALOPS-OTF" },
  "world-cyber-ops": { section: "civilian", lookupKey: "PLG-WORLD-CYBEROPS-OTF" },
  "world-special-operations": { section: "civilian", lookupKey: "PLG-WORLD-SPECIALOPERATIONS-OTF" },
  "world-florida": { section: "civilian", lookupKey: "PLG-WORLD-FLORIDA-OTF" },
  "world-texas": { section: "civilian", lookupKey: "PLG-WORLD-TEXAS-OTF" },
  "world-california": { section: "civilian", lookupKey: "PLG-WORLD-CALIFORNIA-OTF" },
  // P-WORLDS.3 (ADR-0703): ten more state worlds, New York to Washington.
  "world-new-york": { section: "civilian", lookupKey: "PLG-WORLD-NEWYORK-OTF" },
  "world-pennsylvania": { section: "civilian", lookupKey: "PLG-WORLD-PENNSYLVANIA-OTF" },
  "world-illinois": { section: "civilian", lookupKey: "PLG-WORLD-ILLINOIS-OTF" },
  "world-ohio": { section: "civilian", lookupKey: "PLG-WORLD-OHIO-OTF" },
  "world-georgia": { section: "civilian", lookupKey: "PLG-WORLD-GEORGIA-OTF" },
  "world-north-carolina": { section: "civilian", lookupKey: "PLG-WORLD-NORTHCAROLINA-OTF" },
  "world-michigan": { section: "civilian", lookupKey: "PLG-WORLD-MICHIGAN-OTF" },
  "world-new-jersey": { section: "civilian", lookupKey: "PLG-WORLD-NEWJERSEY-OTF" },
  "world-virginia": { section: "civilian", lookupKey: "PLG-WORLD-VIRGINIA-OTF" },
  "world-washington": { section: "civilian", lookupKey: "PLG-WORLD-WASHINGTON-OTF" },
  // P-WORLDS.4 (ADR-0704): the next ten states by population, Arizona to South Carolina.
  "world-arizona": { section: "civilian", lookupKey: "PLG-WORLD-ARIZONA-OTF" },
  "world-tennessee": { section: "civilian", lookupKey: "PLG-WORLD-TENNESSEE-OTF" },
  "world-massachusetts": { section: "civilian", lookupKey: "PLG-WORLD-MASSACHUSETTS-OTF" },
  "world-indiana": { section: "civilian", lookupKey: "PLG-WORLD-INDIANA-OTF" },
  "world-missouri": { section: "civilian", lookupKey: "PLG-WORLD-MISSOURI-OTF" },
  "world-maryland": { section: "civilian", lookupKey: "PLG-WORLD-MARYLAND-OTF" },
  "world-colorado": { section: "civilian", lookupKey: "PLG-WORLD-COLORADO-OTF" },
  "world-wisconsin": { section: "civilian", lookupKey: "PLG-WORLD-WISCONSIN-OTF" },
  "world-minnesota": { section: "civilian", lookupKey: "PLG-WORLD-MINNESOTA-OTF" },
  "world-south-carolina": { section: "civilian", lookupKey: "PLG-WORLD-SOUTHCAROLINA-OTF" },
  // P-WORLDS.5 (ADR-0736): Census Vintage 2025 ranks 24 to 33, coming next release.
  "world-alabama": { section: "civilian", lookupKey: "PLG-WORLD-ALABAMA-OTF" },
  "world-louisiana": { section: "civilian", lookupKey: "PLG-WORLD-LOUISIANA-OTF" },
  "world-kentucky": { section: "civilian", lookupKey: "PLG-WORLD-KENTUCKY-OTF" },
  "world-oregon": { section: "civilian", lookupKey: "PLG-WORLD-OREGON-OTF" },
  "world-oklahoma": { section: "civilian", lookupKey: "PLG-WORLD-OKLAHOMA-OTF" },
  "world-connecticut": { section: "civilian", lookupKey: "PLG-WORLD-CONNECTICUT-OTF" },
  "world-utah": { section: "civilian", lookupKey: "PLG-WORLD-UTAH-OTF" },
  "world-nevada": { section: "civilian", lookupKey: "PLG-WORLD-NEVADA-OTF" },
  "world-iowa": { section: "civilian", lookupKey: "PLG-WORLD-IOWA-OTF" },
  "world-arkansas": { section: "civilian", lookupKey: "PLG-WORLD-ARKANSAS-OTF" },
  // P-WORLDS.STORE1: the two Lucid Agent World Packs, the backend's bundle catalog ids and Stripe lookup keys.
  "bundle-sponsor": { section: "civilian", lookupKey: "BND-WORLDS-SPONSOR-OTF" },
  "bundle-patron": { section: "civilian", lookupKey: "BND-WORLDS-PATRON-OTF" },
  leaps: { section: "civilian", lookupKey: null },
  "mdmp-engine": { section: "government", lookupKey: null },
  "joint-planning-engine": { section: "government", lookupKey: null },
};

describe("premium catalog matches the contract", () => {
  test("exactly the contract ids, each in its section, sold ones with their lookup key and link-outs with none", () => {
    expect(PREMIUM_PLUGINS.map((p) => p.id).sort()).toEqual(Object.keys(CONTRACT).sort());
    for (const p of PREMIUM_PLUGINS) {
      const c = CONTRACT[p.id]!;
      expect(p.section).toBe(c.section);
      expect(p.sale === "buy" ? p.lookupKey : null).toBe(c.lookupKey);
    }
  });

  test("the owner grant and Mission Forge are never cards", () => {
    const ids = PREMIUM_PLUGINS.map((p) => p.id);
    expect(ids).not.toContain("premium-all");
    expect(ids.some((id) => /mission/i.test(id))).toBe(false);
    expect(PREMIUM_PLUGINS.some((p) => /mission forge/i.test(`${p.name} ${p.pitch} ${p.lucid}`))).toBe(false);
  });

  test("partner and subscription link-outs say what they are", () => {
    for (const id of ["mdmp-engine", "joint-planning-engine"]) {
      const p = PREMIUM_PLUGINS.find((x) => x.id === id)!;
      expect(p.sale === "link" && p.partner).toBe("Black Arrow Systems");
      expect(p.sale === "link" && /^https:\/\//.test(p.href)).toBe(true);
    }
    const leaps = PREMIUM_PLUGINS.find((x) => x.id === "leaps")!;
    expect(leaps.sale === "link" && leaps.linkLabel).toBe("Subscription on leaps");
  });

  test("every card carries a pitch and a With LUCID Agent line in plain text (no em dashes)", () => {
    for (const p of [...PREMIUM_PLUGINS.map((x) => [x.pitch, x.lucid, x.kicker]), ...FREE_PLUGINS.map((x) => [x.desc, x.lucid])].flat()) {
      expect(p.trim().length).toBeGreaterThan(0);
      expect(p).not.toContain("\u2014");
    }
  });

  test("every bundled media file a card names is actually shipped (offline, no broken posters)", () => {
    const dir = join(import.meta.dir, "assets", "plugins");
    for (const p of PREMIUM_PLUGINS) {
      if (p.media.poster === "webp") expect(existsSync(join(dir, `${p.id}-poster.webp`))).toBe(true);
      if (p.media.loop) expect(existsSync(join(dir, `${p.id}-loop.mp4`))).toBe(true);
    }
  });
});

describe("decideCardAction", () => {
  const allSold = PREMIUM_PLUGINS.filter((p): p is Extract<PremiumPlugin, { sale: "buy" }> => p.sale === "buy");
  const sold = allSold.filter((p) => p.available);
  const unavailable = allSold.filter((p) => !p.available);
  const civilian = sold.filter((p) => p.section === "civilian");
  const government = sold.filter((p) => p.section === "government");

  test("only the packaged and verified plugins are on sale", () => {
    expect(sold.map((p) => p.id).sort()).toEqual(
      ["agentictrade187", "bundle-patron", "bundle-sponsor", "myhome", "pathfinder", "quantum-cloak", ...ALL_WORLDS].sort());
    expect(unavailable.map((p) => p.id).sort()).toEqual(["homeschooltutor", "lucid-meeting-hub", "rapid-survey", "remote-spokes", "tactical-genai-trainer", ...COMING_WORLDS].sort());
  });

  test("an unavailable plugin is Coming soon whatever the facts: never Buy, Request access, Install or Update", () => {
    for (const p of unavailable) for (const f of everyFacts()) {
      expect(decideCardAction(p, f)).toEqual({ kind: "coming-soon" });
      expect(decideCardAction(p, { ...f, sponsor: owned({ packId: SPONSOR_PACK_ID, creditsRemaining: 6, creditsUntil: "2029-11-01T00:00:00.000Z" }) })).toEqual({ kind: "coming-soon" });
    }
    expect(cardActionLabel({ kind: "coming-soon" })).toBe("Coming soon");
  });

  test("every sold plugin walks Sign in -> Buy -> Install -> Installing -> Open -> Update", () => {
    for (const p of sold.filter((x) => !isBundle(x))) {
      const gov: GovAccessStatus = p.section === "government" ? "approved" : "none";
      expect(decideCardAction(p, facts({ signedIn: false, gov })).kind).toBe("signin");
      expect(decideCardAction(p, facts({ gov }))).toEqual({ kind: "buy", price: null });
      expect(decideCardAction(p, facts({ gov, price: ONE_TIME }))).toEqual({ kind: "buy", price: formatPrice(ONE_TIME) });
      expect(decideCardAction(p, facts({ gov, entitlement: owned() })).kind).toBe("install");
      expect(decideCardAction(p, facts({ gov, entitlement: owned(), busy: true })).kind).toBe("installing");
      expect(decideCardAction(p, facts({ gov, entitlement: owned({ latestVersion: "1.0.0" }), installedVersion: "1.0.0" })).kind).toBe(isWorldPlugin(p) ? "open-world" : "open");
      expect(decideCardAction(p, facts({ gov, entitlement: owned({ latestVersion: "1.1.0" }), installedVersion: "1.0.0" }))).toEqual({ kind: "update", to: "1.1.0" });
    }
  });

  test("link-outs never offer Buy, Install or Open, whatever the facts", () => {
    for (const p of PREMIUM_PLUGINS.filter((x) => x.sale === "link")) {
      for (const f of everyFacts()) expect(decideCardAction(p, f).kind).toBe("visit");
    }
  });

  test("a Government plugin offers Buy only with approved access", () => {
    for (const p of government) {
      for (const f of everyFacts()) {
        if (decideCardAction(p, f).kind === "buy") expect(f.gov).toBe("approved");
      }
      expect(decideCardAction(p, facts({ gov: "none" }))).toEqual({ kind: "request-access", declined: false });
      expect(decideCardAction(p, facts({ gov: "declined" }))).toEqual({ kind: "request-access", declined: true });
      expect(decideCardAction(p, facts({ gov: "pending" })).kind).toBe("access-pending");
      expect(decideCardAction(p, facts({ gov: "approved" })).kind).toBe("buy");
    }
  });

  test("Civilian plugins never ask for government access", () => {
    for (const p of civilian) for (const f of everyFacts()) expect(["request-access", "access-pending"]).not.toContain(decideCardAction(p, f).kind);
  });

  test("fail-closed: an expired or stale entitlement buys again; an installed plugin still opens offline", () => {
    const p = civilian[0]!;
    expect(decideCardAction(p, facts({ entitlement: owned({ state: "expired" }) })).kind).toBe("buy");
    expect(decideCardAction(p, facts({ entitlement: owned({ expiresAt: "2026-01-01T00:00:00.000Z" }) })).kind).toBe("buy");
    // Perpetual (ADR-0463): signed out or no longer entitled, an installed plugin opens; it just never updates.
    expect(decideCardAction(p, facts({ signedIn: false, installedVersion: "1.0.0" })).kind).toBe("open");
    expect(decideCardAction(p, facts({ entitlement: owned({ state: "expired", latestVersion: "2.0.0" }), installedVersion: "1.0.0" })).kind).toBe("open");
  });

  test("labels name the price when the store answered, and the target version", () => {
    expect(cardActionLabel({ kind: "buy", price: formatPrice(ONE_TIME) })).toBe(`Buy ${formatPrice(ONE_TIME)}`);
    expect(cardActionLabel({ kind: "buy", price: null })).toBe("Buy");
    expect(cardActionLabel({ kind: "open-world" })).toBe("Open in Visualize");
    expect(cardActionLabel({ kind: "update", to: "1.2.0" })).toBe("Update to 1.2.0");
    expect(cardActionLabel({ kind: "visit", url: "https://x", label: "Visit partner" })).toBe("Visit partner");
  });
});

describe("Lucid Agent Worlds (ADR-0648)", () => {
  const sold = PREMIUM_PLUGINS.filter((p): p is SoldPlugin => p.sale === "buy");
  const worlds = sold.filter(isWorldPlugin);

  test("ADR-0811: the catalog names no price; every sold item's price comes from the store at runtime", () => {
    for (const p of sold) {
      expect(p).not.toHaveProperty("price");
      expect(p).not.toHaveProperty("billing");
      expect(JSON.stringify(p)).not.toMatch(/\$\s*\d/);
    }
  });

  test("P-PLUGINS.PREMIUM2: the Meeting Hub is priced per license with a quote for teams; the Trainer is not", () => {
    const hub = sold.find((p) => p.id === "lucid-meeting-hub")!, tgt = sold.find((p) => p.id === "tactical-genai-trainer")!;
    expect(priceLabel(hub, MONTHLY)).toBe(`${formatPrice(MONTHLY)}/mo per license`);
    expect(priceLabel(hub, null)).toBe("Priced per license, shown at checkout");
    expect(hub.quoteUrl?.startsWith("https://")).toBe(true); // the external opener takes https only
    expect(priceLabel(tgt, MONTHLY)).toBe(`${formatPrice(MONTHLY)}/mo`);
    expect(tgt.quoteUrl).toBeUndefined();
    expect(sold.filter((p) => p.perLicense).map((p) => p.id)).toEqual(["lucid-meeting-hub"]);
  });

  test("seventy civilian world cards, every one on sale (ADR-0738 released the thirty state worlds)", () => {
    expect(worlds.filter((p) => p.available)).toHaveLength(70);
    expect(worlds.filter((p) => !p.available)).toHaveLength(0);
    expect(worlds.map((p) => p.id).sort()).toEqual(ALL_WORLDS);
    for (const p of worlds) {
      expect(p.group).toBe(WORLDS_GROUP);
      expect(p.section).toBe("civilian");
      expect(p.available).toBe(!COMING_WORLDS.includes(p.id));
      if (COMING_WORLDS.includes(p.id)) expect(p.kicker).toBe("Coming next release");
      expect(p.id).toMatch(/^world-[a-z0-9-]+$/);
      expect(p.lookupKey).toMatch(/^PLG-WORLD-[A-Z]+-OTF$/);
    }
    expect(WORLDS_GROUP).toBe("Lucid Agent Worlds");
    expect(PREMIUM_PLUGINS.filter((p) => p.group !== undefined).every((p) => isWorldPlugin(p) || isBundle(p))).toBe(true);
  });

  test("P-WORLDS.STORE1: every world plays its own loop over its own poster", () => {
    for (const p of worlds) expect(p.media).toMatchObject({ loop: true, poster: "webp" });
  });

  test("an installed world opens in Visualize, and still offers Update when entitled to a newer one", () => {
    const w = worlds[0]!;
    expect(decideCardAction(w, facts({ signedIn: false, installedVersion: "1.0.0" }))).toEqual({ kind: "open-world" });
    expect(decideCardAction(w, facts({ entitlement: owned({ latestVersion: "1.1.0" }), installedVersion: "1.0.0" }))).toEqual({ kind: "update", to: "1.1.0" });
  });
});

// P-WORLDS.STORE1: the two Lucid Agent World Packs and the Sponsor pack's world credits.
describe("Lucid Agent World Packs", () => {
  const sold = PREMIUM_PLUGINS.filter((p): p is SoldPlugin => p.sale === "buy");
  const packs = sold.filter(isBundle);
  const world = sold.find((p) => p.id === "world-circus")!;
  const sponsorEnt = (over: Partial<Entitlement> = {}) => owned({ packId: SPONSOR_PACK_ID, creditsRemaining: 4, creditsUntil: "2029-11-01T00:00:00.000Z", ...over });

  test("exactly Patron Class and Sponsor, on sale, under the packs heading, never counted as worlds", () => {
    expect(packs.map((p) => p.id)).toEqual([PATRON_PACK_ID, SPONSOR_PACK_ID]);
    for (const p of packs) {
      expect(p.group).toBe(WORLD_PACKS_GROUP);
      expect(p.kicker).toBe("Lucid Agent World Pack");
      expect(p.available).toBe(true);
      expect(isWorldPlugin(p)).toBe(false);
      expect(p.media).toMatchObject({ loop: true, poster: "webp" });
    }
    expect(WORLD_PACKS_GROUP).toBe("Lucid Agent World Packs");
  });

  test("a pack walks Sign in -> Buy -> Owned and never installs, opens, updates or redeems, whatever the facts", () => {
    for (const p of packs) {
      expect(decideCardAction(p, facts({ signedIn: false })).kind).toBe("signin");
      expect(decideCardAction(p, facts())).toEqual({ kind: "buy", price: null });
      expect(decideCardAction(p, facts({ price: ONE_TIME }))).toEqual({ kind: "buy", price: formatPrice(ONE_TIME) });
      expect(decideCardAction(p, facts({ entitlement: owned({ state: "expired" }) })).kind).toBe("buy");
      for (const f of everyFacts()) {
        expect(["signin", "buy", "owned"]).toContain(decideCardAction(p, { ...f, sponsor: sponsorEnt() }).kind);
      }
    }
    const patron = packs.find((p) => p.id === PATRON_PACK_ID)!, sponsor = packs.find((p) => p.id === SPONSOR_PACK_ID)!;
    expect(decideCardAction(patron, facts({ entitlement: owned({ coverUntil: "2029-11-01T00:00:00.000Z" }) }))).toEqual({ kind: "owned", credits: null });
    expect(decideCardAction(sponsor, facts({ entitlement: sponsorEnt() }))).toEqual({ kind: "owned", credits: 4 });
    expect(decideCardAction(sponsor, facts({ entitlement: sponsorEnt({ creditsUntil: "2026-01-01T00:00:00.000Z" }) }))).toEqual({ kind: "owned", credits: 0 });
  });

  test("owned labels and foot meta stay one short line", () => {
    expect(cardActionLabel({ kind: "owned", credits: 4 })).toBe("Owned");
    expect(cardActionLabel({ kind: "redeem" })).toBe("Use a credit");
    expect(ownedPackMeta({ kind: "owned", credits: 4 })).toBe("4 world credits left");
    expect(ownedPackMeta({ kind: "owned", credits: 1 })).toBe("1 world credit left");
    expect(ownedPackMeta({ kind: "owned", credits: 0 })).toBe("No world credits left");
    expect(ownedPackMeta({ kind: "owned", credits: null })).toBe("Every world unlocked");
  });

  test("a live Sponsor credit turns a world's Buy into Use a credit, and only that", () => {
    expect(decideCardAction(world, facts({ sponsor: sponsorEnt() }))).toEqual({ kind: "redeem" });
    // Signed out, owned, installed or busy: the existing states win.
    expect(decideCardAction(world, facts({ signedIn: false, sponsor: sponsorEnt() })).kind).toBe("signin");
    expect(decideCardAction(world, facts({ entitlement: owned(), sponsor: sponsorEnt() })).kind).toBe("install");
    expect(decideCardAction(world, facts({ installedVersion: "1.0.0", sponsor: sponsorEnt() })).kind).toBe("open-world");
    expect(decideCardAction(world, facts({ busy: true, sponsor: sponsorEnt() })).kind).toBe("installing");
    // Fail-closed: no credits, lapsed credits, an expired or missing Sponsor pack all leave Buy.
    for (const sponsor of [null, undefined, sponsorEnt({ creditsRemaining: 0 }), sponsorEnt({ creditsUntil: "2026-01-01T00:00:00.000Z" }),
      sponsorEnt({ state: "expired" }), sponsorEnt({ creditsRemaining: undefined }), sponsorEnt({ creditsRemaining: Number.NaN })]) {
      expect(decideCardAction(world, facts({ sponsor }))).toEqual({ kind: "buy", price: null });
    }
    // An app never takes a world credit.
    const app = sold.find((p) => p.id === "pathfinder")!;
    expect(decideCardAction(app, facts({ sponsor: sponsorEnt() })).kind).toBe("buy");
  });

  test("sponsorCredits reads only an entitled, unlapsed pack", () => {
    expect(sponsorCredits(sponsorEnt(), NOW)).toBe(4);
    expect(sponsorCredits(sponsorEnt({ creditsRemaining: 2.7 }), NOW)).toBe(2);
    expect(sponsorCredits(sponsorEnt({ creditsRemaining: -3 }), NOW)).toBe(0);
    expect(sponsorCredits(sponsorEnt({ expiresAt: "2026-01-01T00:00:00.000Z" }), NOW)).toBe(0);
    expect(sponsorCredits(null, NOW)).toBe(0);
  });
});

describe("private installs next to the store (ADR-0505)", () => {
  const priv = (over: Partial<InstalledFacts> = {}): InstalledFacts => ({ id: "pathfinder", version: "1.0.0", source: "private", signed: false, ...over });

  test("a private copy is never the purchased package: the store card neither opens nor updates it", () => {
    const p = PREMIUM_PLUGINS.find((x) => x.id === "pathfinder")!;
    expect(storeInstalledVersion(priv())).toBeNull();
    expect(storeInstalledVersion(priv({ source: "catalog" }))).toBe("1.0.0");
    expect(storeInstalledVersion(undefined)).toBeNull();
    const ent = owned({ latestVersion: "2.0.0" });
    expect(decideCardAction(p, facts({ entitlement: ent, installedVersion: storeInstalledVersion(priv()) })).kind).toBe("install");
    expect(decideCardAction(p, facts({ entitlement: ent, installedVersion: storeInstalledVersion(priv({ source: "catalog" })) }))).toEqual({ kind: "update", to: "2.0.0" });
  });

  test("the provenance chip always names a private unsigned install", () => {
    expect(provenanceChip(priv())).toEqual({ tone: "warn", label: "Private, unsigned" });
    expect(provenanceChip(priv({ signed: true }))).toEqual({ tone: "ok", label: "Private, signed by TECHLEAD 187 LLC" });
    expect(provenanceChip(priv({ source: "catalog", signed: true }))).toEqual({ tone: "ok", label: "LUCID store" });
  });
});

describe("isNewerVersion", () => {
  test("numeric semver, prereleases below their release, garbage never newer", () => {
    expect(isNewerVersion("0.10.0", "0.9.9")).toBe(true);
    expect(isNewerVersion("1.0.0", "1.0.0")).toBe(false);
    expect(isNewerVersion("1.0.0", "1.0.0-beta.2")).toBe(true);
    expect(isNewerVersion("1.0.0-beta.10", "1.0.0-beta.2")).toBe(true);
    expect(isNewerVersion("1.0.0-beta.2", "1.0.0")).toBe(false);
    expect(isNewerVersion("latest", "1.0.0")).toBe(false);
    expect(isNewerVersion(null, "1.0.0")).toBe(false);
  });
});

describe("drawer preferences and forms", () => {
  test("the toggle defaults to PREMIUM; only an explicit FREE or INSTALLED sticks", () => {
    expect(parseTierPref(null)).toBe("premium");
    expect(parseTierPref("")).toBe("premium");
    expect(parseTierPref("FREE")).toBe("premium");
    expect(parseTierPref("free")).toBe("free");
    expect(parseTierPref("installed")).toBe("installed");
    expect(parseTierPref("private")).toBe("premium");
  });

  test("CAGE or UEI: 5 or 12 alphanumerics, blank allowed", () => {
    expect(parseCageOrUei(" 1abc2 ")).toEqual({ cage: "1ABC2" });
    expect(parseCageOrUei("ab12cd34ef56")).toEqual({ uei: "AB12CD34EF56" });
    expect(parseCageOrUei("")).toEqual({});
    expect("error" in parseCageOrUei("12-34")).toBe(true);
  });
});

describe("free catalog", () => {
  test("Excalidraw stays first; Obsidian, Git and the shipped capabilities are built-in", () => {
    expect(sortFree(FREE_PLUGINS)[0]!.id).toBe("excalidraw");
    const status = Object.fromEntries(FREE_PLUGINS.map((p) => [p.id, p.status]));
    for (const id of ["obsidian", "git", "browser", "codegraph", "openfilm", "whisper", "knowledge-graph"]) expect(status[id]).toBe("built-in");
  });

  test("ids and ranks are unique, retired ids stay retired, and every project link is an https GitHub repo", () => {
    expect(new Set(FREE_PLUGINS.map((p) => p.id)).size).toBe(FREE_PLUGINS.length);
    expect(new Set(FREE_PLUGINS.map((p) => p.rank)).size).toBe(FREE_PLUGINS.length);
    for (const retired of ["copilot", "brat", "url-into-selection", "readwise"]) expect(FREE_PLUGINS.some((p) => p.id === retired)).toBe(false);
    for (const p of FREE_PLUGINS) if (p.repo) expect(p.repo).toMatch(/^https:\/\/github\.com\/[\w.-]+\/[\w.-]+$/);
    expect(FREE_PLUGINS.filter((p) => p.status === "planned").every((p) => !!p.repo)).toBe(true);
  });
});

// ADR-0541: Herd is an optional free add-on. Its card installs only on Install, and only what this build ships.
describe("optional add-ons", () => {
  const addonFacts = (over: Partial<AddonFacts> = {}): AddonFacts => ({ listed: true, offeredVersion: "0.1.0", installed: null, busy: false, ...over });
  const herdInstalled: InstalledFacts = { id: "herd", version: "0.1.0", source: "private", signed: true };

  test("Herd is a free add-on row with terminal commands, never a store plugin", () => {
    const herd = FREE_PLUGINS.find((p) => p.id === "herd");
    expect(herd).toMatchObject({ name: "Herd", status: "add-on" });
    expect(herd?.repo).toBeUndefined();
    expect(herd?.howTo?.[0]?.command).toBe("lucid herd");
    expect(PREMIUM_PLUGINS.some((p) => p.id === "herd")).toBe(false);
    expect(FREE_PLUGINS.filter((p) => p.status === "add-on").every((p) => (p.howTo?.length ?? 0) > 0)).toBe(true);
  });

  test("not installed: Install when this build offers it, Not in this build when it does not, Checking before the list answers", () => {
    expect(decideAddonAction(addonFacts())).toEqual({ kind: "install", version: "0.1.0" });
    expect(decideAddonAction(addonFacts({ offeredVersion: null }))).toEqual({ kind: "not-offered" });
    expect(decideAddonAction(addonFacts({ listed: false, offeredVersion: null }))).toEqual({ kind: "checking" });
    expect(addonActionLabel({ kind: "not-offered" })).toBe("Not in this build");
    expect(addonActionLabel({ kind: "install", version: "0.1.0" })).toBe("Install");
  });

  test("installed: Open whatever this build offers; in-flight work shows Installing", () => {
    expect(decideAddonAction(addonFacts({ installed: herdInstalled }))).toEqual({ kind: "open" });
    expect(decideAddonAction(addonFacts({ installed: herdInstalled, offeredVersion: null }))).toEqual({ kind: "open" });
    expect(decideAddonAction(addonFacts({ installed: herdInstalled, listed: false }))).toEqual({ kind: "open" });
    expect(decideAddonAction(addonFacts({ busy: true }))).toEqual({ kind: "installing" });
    expect(addonActionLabel({ kind: "open" })).toBe("Open");
  });

  test("ADR-0563: a newer offered package shows Update; the same or an older one stays Open", () => {
    expect(decideAddonAction(addonFacts({ installed: herdInstalled, offeredVersion: "0.2.1" }))).toEqual({ kind: "update", from: "0.1.0", to: "0.2.1" });
    expect(addonActionLabel({ kind: "update", from: "0.1.0", to: "0.2.1" })).toBe("Update");
    expect(decideAddonAction(addonFacts({ installed: { ...herdInstalled, version: "0.3.0" }, offeredVersion: "0.2.1" }))).toEqual({ kind: "open" });
    expect(decideAddonAction(addonFacts({ installed: herdInstalled, offeredVersion: "0.1.0" }))).toEqual({ kind: "open" });
    expect(decideAddonAction(addonFacts({ installed: herdInstalled, offeredVersion: "garbled" }))).toEqual({ kind: "open" });
    expect(decideAddonAction(addonFacts({ installed: herdInstalled, offeredVersion: "0.2.1", busy: true }))).toEqual({ kind: "installing" });
  });

  test("no fact turns a build without the package into Install", () => {
    for (const listed of [false, true])
      for (const busy of [false, true])
        expect(decideAddonAction(addonFacts({ listed, busy, offeredVersion: null })).kind).not.toBe("install");
  });
});

// ADR-0811: the store's live prices (getPrices), parsed fail-closed and shown without ever guessing.
describe("store prices", () => {
  test("parseStorePrices keeps well-formed entries as exactly { cents, currency, interval }", () => {
    expect(parseStorePrices({ a: ONE_TIME, b: MONTHLY, c: { ...YEARLY, extra: "x" } })).toEqual({ a: ONE_TIME, b: MONTHLY, c: YEARLY });
    expect(parseStorePrices({ free: { cents: 0, currency: "eur", interval: null } })).toEqual({ free: { cents: 0, currency: "eur", interval: null } });
  });

  test("parseStorePrices drops every bad shape, and anything but an object is {}", () => {
    const bad: unknown[] = [
      null, "x", 1234, [ONE_TIME],
      { currency: "usd", interval: null },
      { ...ONE_TIME, cents: "1234" }, { ...ONE_TIME, cents: 12.5 }, { ...ONE_TIME, cents: -1 }, { ...ONE_TIME, cents: Number.NaN }, { ...ONE_TIME, cents: Number.POSITIVE_INFINITY },
      { ...ONE_TIME, currency: "USD" }, { ...ONE_TIME, currency: "us" }, { ...ONE_TIME, currency: "usdx" }, { ...ONE_TIME, currency: 840 },
      { cents: 1234, currency: "usd" }, { ...ONE_TIME, interval: "week" }, { ...ONE_TIME, interval: "monthly" }, { ...ONE_TIME, interval: false },
    ];
    for (const v of bad) expect(parseStorePrices({ item: v, keep: ONE_TIME })).toEqual({ keep: ONE_TIME });
    for (const raw of [undefined, null, "prices", 7, true, [ONE_TIME]]) expect(parseStorePrices(raw)).toEqual({});
  });

  test("priceLabel: one-time, monthly, yearly, per license, and unknown with no number", () => {
    const amount = formatPrice(ONE_TIME);
    expect(amount).toMatch(/^\$\d+\.\d{2}$/);
    expect(priceLabel({}, ONE_TIME)).toBe(`One-time ${amount}`);
    expect(priceLabel({}, MONTHLY)).toBe(`${formatPrice(MONTHLY)}/mo`);
    expect(priceLabel({}, YEARLY)).toBe(`${formatPrice(YEARLY)}/yr`);
    expect(priceLabel({ perLicense: true }, MONTHLY)).toBe(`${formatPrice(MONTHLY)}/mo per license`);
    expect(priceLabel({ perLicense: true }, ONE_TIME)).toBe(`One-time ${amount} per license`);
    expect(priceLabel({}, null)).toBe("Price shown at checkout");
    expect(priceLabel({}, undefined)).toBe("Price shown at checkout");
    expect(priceLabel({ perLicense: true }, null)).toBe("Priced per license, shown at checkout");
    for (const s of [priceLabel({}, null), priceLabel({ perLicense: true }, null)]) expect(s).not.toMatch(/\d/);
  });

  test("decideCardAction's Buy carries the formatted store price, or null when it is unknown", () => {
    const p = PREMIUM_PLUGINS.find((x): x is SoldPlugin => x.sale === "buy" && x.available && x.section === "civilian" && !isBundle(x))!;
    expect(decideCardAction(p, facts({ price: MONTHLY }))).toEqual({ kind: "buy", price: formatPrice(MONTHLY) });
    expect(decideCardAction(p, facts({ price: null }))).toEqual({ kind: "buy", price: null });
    expect(decideCardAction(p, facts())).toEqual({ kind: "buy", price: null });
    expect(cardActionLabel(decideCardAction(p, facts()))).toBe("Buy");
    // a price never turns another state into Buy
    expect(decideCardAction(p, facts({ price: ONE_TIME, signedIn: false })).kind).toBe("signin");
    expect(decideCardAction(p, facts({ price: ONE_TIME, entitlement: owned() })).kind).toBe("install");
  });
});
