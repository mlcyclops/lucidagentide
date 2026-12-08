// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_update_1_layouts.mjs
//
// P-UPDATE.1 (ADR-0741), beside demo_p_update_1.mjs. With real input in a QA instance it proves:
//   1. with Ask Lucid closed, docked right, docked bottom and floating, in a wide window, the app's minimum window
//      (940x600) and a narrow one, the Ready card's
//      Install and Later buttons are the topmost element at their centers and the card covers none of Ask Lucid's
//      controls (transcript chips included) nor the composer's #input, #send and tools (it sits beside Ask Lucid; in a narrow window with Ask Lucid open no
//      spot is clear, so the card is held and the About rail button is flagged until there is room);
//   2. a background Ready card leaves focus where it was (the composer); a manual one focuses its first choice, but
//      never while the person types in a field; a choice gives focus back; a repaint keeps focus on the same choice;
//      a progress repaint patches the same card node (no entrance replay); Esc inside the card sends Later;
//   3. while a blocking overlay (OPEN_OVERLAY in renderer/overlays.ts: modals, .fb sheets and scrims, the palette,
//      the coach card) is open the card is held and covers none of its controls; it shows once the overlay closes.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_update_1_layouts.mjs

const READY = {
  phase: "ready", version: "2.9.0", fraction: 1, eta: null,
  detail: "2 agents are idle or stuck. A working agent keeps running and picks up the new version when it next starts.",
  choices: [{ label: "Stop 2 idle or stuck agents and restart" }, { label: "Restart and keep every agent" }, { label: "Later" }],
};
const WINDOWS = [{ name: "wide", width: 1440, height: 900 }, { name: "min", width: 940, height: 600 }, { name: "narrow", width: 480, height: 820 }];

export async function verifyUpdateCardLayouts(page) {
  const assert = (c, m) => { if (!c) throw new Error(m); };
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  const show = (s) => page.evaluate((x) => window.__lucidUpdateCard(x), s);
  const results = [];
  await page.evaluate(() => {
    window.__updChose = [];
    try { window.lucid = Object.assign(window.lucid ?? {}, { updateChoice: (i) => window.__updChose.push(i) }); } catch { /* read-only bridge */ }
  });
  const probe = () => page.evaluate(() => {
    const card = document.querySelector("#updateCard");
    const ald = [...document.querySelectorAll(".ald, .ald-pill")].map((n) => n.getBoundingClientRect()).filter((r) => r.width > 0);
    const r = card?.getBoundingClientRect();
    const covered = [...(card?.querySelectorAll("button") ?? [])].map((b) => {
      const q = b.getBoundingClientRect();
      const hit = document.elementFromPoint(q.left + q.width / 2, q.top + q.height / 2);
      return b === hit || b.contains(hit) ? null : `${b.textContent.trim()} under ${hit ? `${hit.tagName}.${hit.className}` : "nothing"}`;
    }).filter(Boolean);
    const overlap = r ? ald.some((a) => a.left < r.right && r.left < a.right && a.top < r.bottom && r.top < a.bottom) : false;
    // Every Ask Lucid control, transcript chips included: the card covers none of them, ever.
    const hidesAsk = [...document.querySelectorAll(".ald button, .ald textarea, .ald input, .ald a, .ald [role=button], .ald-pill")].filter((n) => n.getBoundingClientRect().width > 0).map((n) => {
      const q = n.getBoundingClientRect();
      const hit = document.elementFromPoint(q.left + q.width / 2, q.top + q.height / 2);
      return card?.contains(hit) ? (n.getAttribute("aria-label") || n.textContent.trim() || n.className).slice(0, 30) : null;
    }).filter(Boolean);
    // The composer row: #input, #send and every composer tool; the card never sits over any of them.
    const hidesComposer = [...document.querySelectorAll("#input, #send, #composerTools button")].filter((n) => n.getBoundingClientRect().width > 0).map((n) => {
      const q = n.getBoundingClientRect();
      const hit = document.elementFromPoint(q.left + q.width / 2, q.top + q.height / 2);
      const r2 = card && !card.hidden ? card.getBoundingClientRect() : null;
      const under = r2 && q.left < r2.right && r2.left < q.right && q.top < r2.bottom && r2.top < q.bottom;
      return card?.contains(hit) || under ? n.id || (n.getAttribute("aria-label") || n.textContent.trim()).slice(0, 30) : null;
    }).filter(Boolean);
    return { hidesAsk, hidesComposer, held: document.querySelector("#railAbout")?.hasAttribute("data-upd-held") ?? false, heldName: document.querySelector("#railAbout")?.getAttribute("aria-label") ?? "", shown: !!card && !card.hidden && r.width > 0, covered, overlap, inside: r && r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight };
  });

  const panelOpen = () => page.evaluate(() => { const d = document.querySelector(".ald"); return !!d && d.getBoundingClientRect().width > 0; });
  // Open means laid out AND slid in: docked bottom, the panel animates up from below the window, and a click on a
  // dock tool while it is still off-screen fails ("Node is either not clickable").
  const panelSettled = () => page.waitForFunction(() => {
    const t = document.querySelector(".ald .ald-tool");
    const r = t?.getBoundingClientRect();
    return !!r && r.width > 0 && r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth;
  }, { timeout: 5000 });
  const wasOpen = await panelOpen();
  const startMode = await (async () => {
    if (!wasOpen) await page.click("#tbAskLucid");
    await panelSettled();
    return page.evaluate(() => document.querySelector(".ald [aria-pressed=\"true\"].ald-tool")?.getAttribute("aria-label") ?? null);
  })();
  try {
    // 1. Ask Lucid in every dock mode
    for (const win of WINDOWS) {
      await page.setViewport({ width: win.width, height: win.height });
      for (const mode of ["Closed", "Dock right", "Dock bottom", "Float"]) {
        if (mode === "Closed") {
          if (await panelOpen()) await page.click("#tbAskLucid");
        } else {
          if (!(await panelOpen())) await page.click("#tbAskLucid");
          await panelSettled();
          await page.click(`.ald .ald-tool[aria-label="${mode}"]`);
        }
        await pause(450);
        await show(READY);
        await pause(400);
        const c = await probe();
        const where = `${win.name} ${mode}`;
        assert(c.hidesComposer.length === 0, `${where}: the card covers composer controls: ${c.hidesComposer.join("; ")}`);
        assert(c.hidesAsk.length === 0, `${where}: the card covers Ask Lucid controls: ${c.hidesAsk.join("; ")}`);
        if (win.name !== "wide" && mode !== "Closed" && !c.shown) {
          // no spot clears Ask Lucid and the composer here: the card is held (About flagged) instead of drawn over it
          assert(!c.shown && c.held, `${where}: want the card held with About flagged, got shown=${c.shown} held=${c.held}`);
          assert(/update ready/i.test(c.heldName), `${where}: the held About button has no accessible name for the update ("${c.heldName}")`);
          results.push(`${where} (held)`);
          continue;
        }
        assert(c.shown && !c.held, `${where}: the card is not shown (held=${c.held})`);
        assert(c.inside, `${where}: the card runs off the window`);
        assert(c.covered.length === 0, `${where}: covered: ${c.covered.join("; ")}`);
        assert(!c.overlap, `${where}: the card overlaps Ask Lucid`);
        results.push(where);
      }
    }
    await page.setViewport({ width: 1440, height: 900 });
    if (!(await panelOpen())) await page.click("#tbAskLucid");
    if (startMode) await page.click(`.ald .ald-tool[aria-label="${startMode}"]`).catch(() => {});
    await show(null);

    // 2. focus: background card leaves it, manual card takes it, repaint keeps it, Esc means Later
    await page.evaluate(() => { const t = document.createElement("textarea"); t.id = "__updFocusProbe"; t.style.cssText = "position:fixed;left:0;top:0;width:40px;height:20px"; document.body.append(t); t.focus(); });
    await show(READY);
    await pause(400);
    const bg = await page.evaluate(() => document.activeElement?.id);
    const said = await page.evaluate(() => document.querySelector("[aria-live=polite]#updLive")?.textContent ?? "");
    assert(said.includes(READY.version), `a background Ready card was not announced in a polite live region ("${said}")`);
    assert(bg === "__updFocusProbe", `a background Ready card moved focus to ${bg}`);
    await page.keyboard.press("Enter"); // the keystroke meant for the composer must not choose anything
    assert((await page.evaluate(() => window.__updChose.length)) === 0, "Enter in the composer chose an update option");
    // typing in a field: a manual card does not take focus either (Space or Enter there must not restart the app)
    await show({ ...READY, manual: true });
    await pause(400);
    const busy = await page.evaluate(() => document.activeElement?.id);
    assert(busy === "__updFocusProbe", `a manual Ready card took focus from a field being typed in (${busy})`);
    await show(null);
    // the person clicked a button (About's Check for updates): the manual card takes focus, a choice gives it back
    await page.evaluate(() => { const b = document.createElement("button"); b.id = "__updBtnProbe"; b.style.cssText = "position:fixed;left:0;top:30px;width:40px;height:20px"; document.body.append(b); b.focus(); });
    await show({ ...READY, manual: true });
    await pause(400);
    const manual = await page.evaluate(() => document.activeElement?.dataset.choice);
    assert(manual === String(READY.choices.length - 1), `a manual Ready card did not focus Later, its last choice (${manual})`);
    await page.keyboard.press("Escape");
    await pause(100);
    const back = await page.evaluate(() => document.activeElement?.id);
    assert(back === "__updBtnProbe", `a choice did not give focus back (${back})`);
    // progress repaints patch the same node: the entrance animation does not replay and the bar width transitions
    await show({ phase: "download", version: "2.9.0", fraction: 0.2, eta: "about 3 min", choices: [] });
    await pause(450);
    await page.evaluate(() => { window.__updNode = document.querySelector("#updateCard"); });
    await show({ phase: "download", version: "2.9.0", fraction: 0.6, eta: "about 1 min", choices: [] });
    const same = await page.evaluate(() => {
      const c = document.querySelector("#updateCard");
      return { same: c === window.__updNode, now: c.querySelector(".upd-bar").getAttribute("aria-valuenow"), anim: c.getAnimations().length };
    });
    assert(same.same && same.now === "60" && same.anim === 0, `a progress repaint rebuilt the card (same=${same.same}, now=${same.now}, entrance animations=${same.anim})`);
    results.push("progress patched in place");
    await page.evaluate(() => document.querySelector("#__updFocusProbe").focus());
    // a manual card held behind a dialog shows later while the person types: it must not take focus then
    await show(null);
    await page.evaluate(() => { const d = document.createElement("div"); d.id = "__updBlock"; d.className = "modal-ov"; document.body.append(d); document.querySelector("#__updFocusProbe").focus(); });
    await show({ ...READY, manual: true });
    await pause(300);
    await page.evaluate(() => document.querySelector("#__updBlock").remove());
    await pause(400);
    const typing = await page.evaluate(() => ({ id: document.activeElement?.id, shown: !document.querySelector("#updateCard").hidden }));
    assert(typing.shown && typing.id === "__updFocusProbe", `a held manual card took focus from typing when it showed (${typing.id}, shown=${typing.shown})`);
    await show({ ...READY, manual: true });
    await pause(400);
    await page.focus('#updateCard [data-choice="1"]');
    await show({ ...READY, manual: true, detail: "repaint" });
    await pause(400);
    const kept = await page.evaluate(() => document.activeElement?.dataset.choice);
    assert(kept === "1", `a repaint moved focus off the second choice (${kept})`);
    await page.keyboard.press("Escape");
    await pause(100);
    const esc = await page.evaluate(() => ({ chose: window.__updChose.at(-1), card: !!document.querySelector("#updateCard") }));
    assert(esc.chose === READY.choices.length - 1 && !esc.card, `Esc sent ${esc.chose} (want ${READY.choices.length - 1}) card=${esc.card}`);
    const described = await page.evaluate((s) => { window.__lucidUpdateCard(s); const c = document.querySelector("#updateCard"); const d = document.getElementById(c.getAttribute("aria-describedby") ?? ""); return d?.classList.contains("upd-detail"); }, READY);
    assert(described, "the card is not aria-describedby its detail");
    results.push("focus and Esc");

    // 3. held behind every blocking dialog, shown once it closes
    for (const cls of ["modal-ov", "fb", "fb-scrim", "dod-scrim", "coach-card show", "palette show", "goal-scrim", "figma-scrim", "mkt-scrim"]) {
      await page.evaluate((k) => {
        const d = document.createElement("div");
        d.id = "__updBlock"; d.className = k;
        d.style.cssText = "position:fixed;right:0;bottom:0;width:420px;height:400px;z-index:255;display:block;visibility:visible;opacity:1;pointer-events:auto;background:#888";
        d.innerHTML = '<button type="button" style="position:absolute;right:30px;bottom:30px;width:200px;height:40px">Next</button>';
        document.body.append(d);
      }, cls);
      await pause(400);
      const held = await page.evaluate(() => {
        const b = document.querySelector("#__updBlock button").getBoundingClientRect();
        const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
        const card = document.querySelector("#updateCard");
        return { what: hit ? `${hit.tagName}.${hit.className}` : "nothing", top: !!hit?.closest("#__updBlock"), hidden: !card || card.hidden || card.getBoundingClientRect().width === 0 };
      });
      assert(held.hidden && held.top, `.${cls}: card hidden=${held.hidden}, dialog button on top=${held.top} (${held.what})`);
      await page.evaluate(() => document.querySelector("#__updBlock").remove());
      await pause(400);
      const back = await probe();
      assert(back.shown && back.covered.length === 0, `.${cls}: the card did not come back after the dialog closed`);
      results.push(`held behind .${cls}`);
    }
  } finally {
    await page.evaluate(() => { window.__lucidUpdateCard?.(null); document.querySelector("#__updFocusProbe")?.remove(); document.querySelector("#__updBtnProbe")?.remove(); document.querySelector("#__updBlock")?.remove(); }).catch(() => {});
    await page.setViewport(null).catch(() => {});
    if (!wasOpen && (await panelOpen().catch(() => false))) await page.click("#tbAskLucid").catch(() => {}); // leave Ask Lucid as found
  }
  return results;
}

if (process.argv[1]?.endsWith("demo_p_update_1_layouts.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    const r = await verifyUpdateCardLayouts(page);
    console.log(`P-UPDATE.1 layouts passed: ${r.join(", ")}.`);
  } finally { await browser.disconnect(); }
}
