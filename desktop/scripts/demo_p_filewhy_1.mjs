// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_filewhy_1.mjs
//
// P-FILEWHY.1: real-browser regression for "a file that does not open says why". A reply links to a file that is
// not UTF-8 text; the user clicks the link. At four window sizes this script proves that:
//   1. a notice carries the engine's reason, and is the topmost thing at its own center;
//   2. the editor did not open on a damaged copy of the file;
//   3. the notice sits inside the window.
// Only the model's reply is made up (the page's /api/chat request is answered in the page); the link and the read of the
// file go to the real engine. The caller owns the page, first-run setup, engine and browser lifecycle; run it
// against an isolated QA engine or a second instance, never a user's working session.
//
// LUCID_DEMO_FILE is a code file inside the engine's workspace (not one the Preview shows) whose bytes are not
// UTF-8, for example:
//   printf 'caf\351\n' > <workspace>/latin1.ts
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:5329/ LUCID_DEMO_FILE=/abs/latin1.ts node desktop/scripts/demo_p_filewhy_1.mjs

const SIZES = [[940, 600], [1320, 860], [1920, 1080], [2560, 1440]];
const REASON = "is not UTF-8 text";

export async function verifyFileMessage(page, file) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const results = [];
  // The model's reply, made up: the page's chat request is answered in the page, every other request goes out.
  await page.evaluate((path) => {
    const real = window.fetch;
    window.__filewhyFetch = real;
    window.fetch = (input, init) => {
      if (new URL(input instanceof Request ? input.url : input, location.href).pathname !== "/api/chat") return real(input, init);
      const text = `See [the file](${path}).`;
      const lines = [{ type: "token", text }, { type: "done", text, model: "m" }];
      return Promise.resolve(new Response(lines.map((l) => JSON.stringify(l)).join("\n") + "\n", { headers: { "content-type": "application/x-ndjson" } }));
    };
  }, file);
  try {
    await page.waitForSelector("#input", { visible: true });
    await page.click("#input");
    await page.keyboard.type("show me the file");
    await page.keyboard.press("Enter");
    const link = `a[href="${file}"]`;
    await page.waitForSelector(link, { visible: true, timeout: 10000 });
    for (const [width, height] of SIZES) {
      const size = `${width}x${height}`;
      await page.setViewport({ width, height });
      await pause(400);
      const target = await page.$(link);
      await target.evaluate((n) => n.scrollIntoView({ block: "center" }));
      await target.click();
      await page.waitForFunction((why) => [...document.querySelectorAll(".toast")].some((t) => t.textContent.includes(why)), { timeout: 5000 }, REASON)
        .catch(async () => { throw new Error(`${size}: no notice with the reason; notices: ${await page.evaluate(() => [...document.querySelectorAll(".toast")].map((t) => t.textContent.trim()).join(" | "))}`); });
      await pause(400); // the notice slides in
      const seen = await page.evaluate((why) => {
        const toast = [...document.querySelectorAll(".toast")].find((t) => t.textContent.includes(why));
        const r = (toast.querySelector(".toast-card") ?? toast).getBoundingClientRect();
        const ide = document.querySelector("#idePanel");
        return {
          text: toast.textContent.replace(/\s+/g, " ").trim(),
          onTop: toast.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)),
          inside: r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight,
          editorOpen: ide?.getAttribute("aria-hidden") === "false",
        };
      }, REASON);
      assert(seen.onTop, `${size}: the notice is covered`);
      assert(seen.inside, `${size}: the notice is off the window`);
      assert(!seen.editorOpen, `${size}: the editor opened on a file it cannot read`);
      results.push({ size, text: seen.text });
      await page.evaluate(() => document.querySelectorAll(".toast").forEach((t) => t.remove()));
    }
  } finally {
    await page.evaluate(() => { window.fetch = window.__filewhyFetch; delete window.__filewhyFetch; });
  }
  return results;
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const { connect } = await import("puppeteer-core");
  const browser = await connect({ browserWSEndpoint: process.env.LUCID_DEMO_CDP_URL, defaultViewport: null });
  try {
    const url = process.env.LUCID_DEMO_URL;
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No existing QA page at ${url}`);
    console.log(JSON.stringify(await verifyFileMessage(page, process.env.LUCID_DEMO_FILE), null, 2));
    console.log("P-FILEWHY.1 passed: a file that does not open says why, at four window sizes.");
  } finally { await browser.disconnect(); }
}
