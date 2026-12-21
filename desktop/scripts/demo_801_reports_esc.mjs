// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_801_reports_esc.mjs
//
// #801: Escape closes the Engineering Reports modal. For each window size this script opens Reports from the rail
// with a real click, presses Escape, and asserts .reports-modal is gone. It also checks Esc typed inside a select in
// the modal still closes it, and that after a rail-toggle close a later Esc on a fresh instance still works (no leak).
// Run against an isolated QA engine, never a user's working session.
//
// Run: node desktop/scripts/demo_801_reports_esc.mjs http://127.0.0.1:8056/
//   (LUCID_DEMO_CDP_URL=ws://... to attach to a running browser; else CHROME_PATH or the default macOS Chrome launches)

export async function verifyReportsEsc(page) {
  const assert = (c, m) => { if (!c) throw new Error(m); };
  const isOpen = () => page.evaluate(() => !!document.querySelector(".reports-modal"));
  const openReports = async () => {
    await page.click("#railReports");
    await page.waitForSelector(".reports-modal", { visible: true, timeout: 5000 });
  };
  const results = [];
  for (const [width, height] of [[1440, 900], [940, 600]]) {
    await page.setViewport({ width, height });
    if (await isOpen()) await page.keyboard.press("Escape");
    await openReports();
    await page.keyboard.press("Escape");
    assert(!(await isOpen()), `${width}x${height}: Escape did not close Engineering Reports`);
    // Esc while focus is in a select inside the modal.
    await openReports();
    await page.focus("#rpRole");
    await page.keyboard.press("Escape");
    assert(!(await isOpen()), `${width}x${height}: Escape inside a select did not close Engineering Reports`);
    // Rail toggle close, then a fresh instance must still close on Escape exactly once.
    await openReports();
    // The scrim may cover the rail in a small window; dispatch the click so the toggle path itself runs.
    await page.$eval("#railReports", (b) => b.click());
    assert(!(await isOpen()), `${width}x${height}: rail toggle did not close Engineering Reports`);
    await openReports();
    await page.keyboard.press("Escape");
    assert(!(await isOpen()), `${width}x${height}: Escape after a rail-toggle close did not close the new instance`);
    results.push({ size: `${width}x${height}`, ok: true });
  }
  return results;
}

if (process.argv[1]?.endsWith("demo_801_reports_esc.mjs")) {
  const url = process.argv[2] ?? process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Usage: node demo_801_reports_esc.mjs <base-url>");
  const { default: puppeteer } = await import("puppeteer-core");
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browser = endpoint
    ? await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null })
    : await puppeteer.launch({ headless: true, executablePath: process.env.CHROME_PATH ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" });
  try {
    const page = await browser.newPage();
    await page.goto(url, { waitUntil: "networkidle2" });
    await page.waitForSelector("#railReports", { timeout: 15000 });
    // Fresh QA profile: skip first-run gates (role, email, tour) until the rail glyph is the topmost element.
    for (let i = 0; i < 15; i++) {
      await new Promise((r) => setTimeout(r, 800));
      const cover = await page.evaluate(() => {
        const r = document.querySelector("#railReports").getBoundingClientRect();
        const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
        if (hit?.closest("#railReports")) return null;
        const ov = hit?.closest(".modal-ov, [id]") ?? document.body;
        const skip = [...ov.querySelectorAll("button")].find((b) => b.dataset.gov === "no" || b.dataset.prov === "later" || /^(Skip|Not now|Close)/i.test(b.textContent.trim()));
        skip?.click();
        return ov.id || ov.className || `${hit?.tagName}.${hit?.className}`;
      });
      if (!cover) break;
    }
    console.log(JSON.stringify(await verifyReportsEsc(page), null, 2));
    console.log("#801 passed: Escape closes Engineering Reports at 1440x900 and 940x600.");
  } finally { endpoint ? await browser.disconnect() : await browser.close(); }
}
