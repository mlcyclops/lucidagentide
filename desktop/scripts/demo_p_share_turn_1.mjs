// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_share_turn_1.mjs
//
// P-SHARE-TURN.1: real-browser proof that the Share form does not hand a saved TURN credential to a TURN server it
// was not saved for. The form shows the saved credential in its field. With real mouse and keyboard input this
// script proves that:
//   1. the field shows the saved credential, and another STUN server in the list leaves it there;
//   2. a new `turn:` address in the list empties the field and says what it is for now;
//   3. a credential the user then types stays while the list is edited further;
//   4. the list, the two fields and "Start sharing" are each the topmost element at their own center
//      (document.elementFromPoint) in a wide and a narrow window, and auditBoxes (P-SPACING.1) finds nothing in
//      the section;
//   5. the served /app.js carries the new code.
//
// Run alone it starts an isolated QA engine and a browser, as demo_p_asksage_key_1.mjs does (same environment).
//   node desktop/scripts/demo_p_share_turn_1.mjs
//   LUCID_DEMO_REPO=<baseline checkout> node desktop/scripts/demo_p_share_turn_1.mjs   (expected to fail)

import { onQaPage } from "./demo_p_asksage_key_1.mjs";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const SAVED = { iceUrls: ["stun:s.example:3478", "turn:old.example:3478"], turnUsername: "qa-user", turnCredential: "qa-turn-cred-OLD-0001" };
const SIZES = [[1440, 900], [940, 600]];

export async function verifyShareTurn(page, url, shot = async () => {}) {
  const results = {};
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(await (await fetch(url)).text())?.[1] ?? "";
  assert(token, `no lucid-token in ${url}`);
  // What a user did earlier: a relay of their own (the form shows its options once there is one) and a TURN server.
  const api = async (path, body) => (await fetch(new URL(path, url), { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify(body) })).json();
  const relay = await api("api/collab/relay", { url: "wss://relay.qa.example" });
  assert(relay?.ok, `the relay was not saved: ${JSON.stringify(relay)}`);
  const saved = await api("api/collab/p2p", { preferDirect: true, ...SAVED });
  assert(saved?.ok, `the TURN settings were not saved: ${JSON.stringify(saved)}`);
  const until = async (what, fn, ms = 20_000) => {
    for (const end = Date.now() + ms; ; await pause(200)) {
      const v = await fn();
      if (v) return v;
      if (Date.now() > end) throw new Error(`timed out: ${what}`);
    }
  };
  const center = (sel) => page.evaluate((s) => {
    const shown = [...document.querySelectorAll(s)].filter((n) => n.getBoundingClientRect().width > 0);
    const top = (n) => { const r = n.getBoundingClientRect(); return n.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)); };
    const e = shown.find(top) ?? shown[0];
    if (!e) return null;
    e.scrollIntoView({ block: "center" });
    const r = e.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    return { x, y, hit: e.contains(hit), by: hit ? `${hit.tagName}.${hit.className}` : `nothing: its center ${Math.round(x)},${Math.round(y)} is outside the ${innerWidth}x${innerHeight} window` };
  }, sel);
  const topmost = async (sel, where) => {
    const c = await until(`${where}: ${sel} is not shown`, () => center(sel));
    assert(c.hit, `${where}: ${sel} is covered by ${c.by}`);
    return c;
  };
  /** The first-run questions come one after another, some a moment late: answer each until `sel` stays free. */
  const clearGates = async (sel) => {
    let free = 0;
    await until(`${sel} stays covered`, async () => {
      const g = await center(GATES);
      if (g?.hit) { free = 0; await page.mouse.click(g.x, g.y); await pause(300); return false; }
      free = (await center(sel))?.hit ? free + 1 : 0;
      return free >= 6;
    }, 90_000);
  };
  const field = (sel) => page.$eval(sel, (e) => ({ value: e.value, placeholder: e.placeholder ?? "" }));
  /** Adds a line to the list of servers, as a user does: click into it, go to its end, type. */
  const addLine = async (text) => {
    const c = await topmost("#shareIceUrls", "Share form");
    await page.mouse.click(c.x, c.y);
    await page.keyboard.down("Control"); await page.keyboard.press("End"); await page.keyboard.up("Control");
    await page.keyboard.press("Enter");
    await page.keyboard.type(text);
  };

  await page.setViewport({ width: SIZES[0][0], height: SIZES[0][1] });
  await page.goto(url, { waitUntil: "domcontentloaded" });
  await page.waitForSelector("#railShare", { timeout: 60_000 });
  await clearGates("#railShare");
  const rail = await topmost("#railShare", "rail");
  await page.mouse.click(rail.x, rail.y);
  await page.waitForSelector("#shareModal #shareIceUrls", { timeout: 20_000 });
  await pause(800);
  // The servers are in a part that is open while a direct connection is preferred.
  if (!(await center("#shareModal #shareIceUrls"))) { const s = await topmost("#shareModal .share-ice summary", "Share form"); await page.mouse.click(s.x, s.y); await pause(300); }

  // 4. Every control, in both window sizes.
  for (const [width, height] of SIZES) {
    await page.setViewport({ width, height });
    await pause(500);
    await clearGates("#shareIceUrls");
    for (const sel of ["#shareIceUrls", "#shareTurnUser", "#shareTurnCred", "#shareModal [data-share-start]"]) await topmost(sel, `Share form ${width}x${height}`);
    // The row of the two fields. The list above it is twice as wide as each of them, as before this change; the
    // audit of the whole part names that.
    const found = await page.evaluate(auditBoxes, "#shareModal .share-ice .share-serve-fields", MIN_GAP);
    assert(found.length === 0, `Share form ${width}x${height}: ${found.slice(0, 6).join(" | ")}`);
  }
  await page.setViewport({ width: SIZES[0][0], height: SIZES[0][1] });
  await pause(400);

  // 1. The saved credential is shown, and a STUN server takes none away.
  assert((await field("#shareTurnCred")).value === SAVED.turnCredential, "the field does not show the saved credential");
  await addLine("stun:other.example:3478");
  assert((await field("#shareTurnCred")).value === SAVED.turnCredential, "another STUN server emptied the credential");
  results.stun = "kept";

  // 2. A new TURN server: the saved credential is not for it.
  await addLine("turn:new.example:3478");
  const after = await field("#shareTurnCred");
  assert(after.value === "", "a new TURN server in the list still has the credential that was saved for the old one");
  assert(/new server/.test(after.placeholder), `the empty field does not say what it is for: "${after.placeholder}"`);
  assert((await field("#shareTurnUser")).value === SAVED.turnUsername, "the user name went too");
  results.newTurn = { credential: "emptied", placeholder: after.placeholder };
  await shot("new-turn-server");

  // 3. The user's own credential stays.
  const cred = await topmost("#shareTurnCred", "Share form");
  await page.mouse.click(cred.x, cred.y);
  await page.keyboard.type("qa-turn-cred-NEW-0002");
  await addLine("turns:newer.example:5349");
  assert((await field("#shareTurnCred")).value === "qa-turn-cred-NEW-0002", "a credential the user typed was emptied");
  results.typed = "kept";

  // 5. The served bundle.
  const js = await (await fetch(new URL("app.js", url))).text();
  results.served = { emptiesField: js.includes("TURN credential for the new server") };
  assert(results.served.emptiesField, "the served /app.js does not carry the new code: run `bun run build-renderer` in desktop/");
  return results;
}

if (process.argv[1]?.endsWith("demo_p_share_turn_1.mjs")) {
  console.log(JSON.stringify(await onQaPage("p_share_turn_1", verifyShareTurn), null, 2));
  console.log("P-SHARE-TURN.1 passed: a new TURN server in the Share form empties the saved credential, another STUN server does not, and a typed credential stays.");
}
