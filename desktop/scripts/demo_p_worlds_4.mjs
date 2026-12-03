// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// P-WORLDS.4 (ADR-0704): the next ten state worlds by population are Coming next release cards in Plugins.
// Attach only to an isolated QA engine and a browser using a disposable profile.
// Start engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7833
// Run: LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9222
//      LUCID_DEMO_URL=http://127.0.0.1:7833/ node desktop/scripts/demo_p_worlds_4.mjs
// Optional: LUCID_DEMO_OUTPUT_DIR, LUCID_DEMO_CDP_URL (instead of BROWSER_URL).
// Same checks as demo_p_worlds_3.mjs (served bytes, Show all, real hit targets, spacing, search, wide and narrow,
// light and dark), over the ten P-WORLDS.4 states. No API interception, fixture injection or purchase requests.

import { resolve } from "node:path";
import { verifyComingWorlds } from "./demo_p_worlds_3.mjs";

export const STATES_4 = ["Arizona", "Tennessee", "Massachusetts", "Indiana", "Missouri", "Maryland", "Colorado", "Wisconsin", "Minnesota", "South Carolina"];
const assert = (ok, message) => { if (!ok) throw new Error(message); };

async function main() {
  const base = process.env.LUCID_DEMO_URL;
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  assert(base && (endpoint || browserURL), "Set LUCID_DEMO_URL and LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL). Start the isolated start_qa_fleet.mjs engine first.");
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Refusing a potentially live user session. Use a disposable browser profile and isolated QA engine, then set LUCID_DEMO_ISOLATED=1.");
  assert(["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname), "QA engine URL must be loopback, never production.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120000 });
  const page = await browser.newPage();
  try {
    const out = resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-4");
    console.log(JSON.stringify(await verifyComingWorlds(page, base, out, { states: STATES_4, total: 70 }), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_4.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
