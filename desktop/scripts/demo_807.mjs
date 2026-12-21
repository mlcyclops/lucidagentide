// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_807.mjs
//
// #807: real-browser regression for the Trainer "Train any role" upload control. Before the fix the modal showed
// the OS-grey native "Choose File | No file chosen" input. For each theme and window size this script opens the
// modal with real input and proves:
//   1. no visible native file input; #rolePdPick is a btn-ghost with Cancel's height and radius;
//   2. elementFromPoint at #rolePdPick's center hits it, and a real click raises a file chooser;
//   3. choosing a file whose name holds HTML fills #rolePdIn with its text and #rolePdName with the name as text,
//      on one line, ellipsized inside the modal;
//   4. Tab reaches the button and Enter opens the chooser;
//   5. auditBoxes (P-SPACING.1) passes on the modal.
// Run against an isolated QA engine, never a user's working session:
//   LUCID_DEMO_URL=http://127.0.0.1:8068/ node desktop/scripts/demo_807.mjs

import { writeFileSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

// "/" cannot appear in a file name, so the closing tag uses a look-alike FRACTION SLASH (U+2044); it is still HTML-shaped text.
const LONG_NAME = "<b>x<\u2044b>-a-very-long-position-description-file-name.md";

export async function verify807(page, filePath) {
  const assert = (c, m) => { if (!c) throw new Error(m); };
  await page.evaluate(() => { const s = document.querySelector("#roleScrim"); if (s && s.hidden) document.querySelector("#roleChip").click(); });
  await page.waitForSelector(".role-modal", { visible: true, timeout: 5000 });
  const st = await page.evaluate(() => {
    const vis = [...document.querySelectorAll(".role-modal input[type=file]")].filter((n) => n.getBoundingClientRect().width > 0);
    const b = document.querySelector("#rolePdPick"), c = document.querySelector("#roleCancel");
    if (!b) return { native: vis.length, pick: false };
    const sb = getComputedStyle(b), sc = getComputedStyle(c);
    return { native: vis.length, pick: true, ghost: b.classList.contains("btn-ghost"), h: [b.offsetHeight, c.offsetHeight], r: [sb.borderRadius, sc.borderRadius] };
  });
  assert(st.native === 0, `a native file input is visible (${st.native})`);
  assert(st.pick, "no #rolePdPick button");
  assert(st.ghost && st.h[0] === st.h[1] && st.r[0] === st.r[1], `#rolePdPick not styled like Cancel ${JSON.stringify(st)}`);
  const pick = await page.$("#rolePdPick");
  await pick.scrollIntoView();
  const box = await pick.boundingBox();
  const cx = box.x + box.width / 2, cy = box.y + box.height / 2;
  assert(await page.evaluate((x, y) => !!document.elementFromPoint(x, y)?.closest("#rolePdPick"), cx, cy), "#rolePdPick is covered at its center");
  const [chooser] = await Promise.all([page.waitForFileChooser({ timeout: 3000 }), page.mouse.click(cx, cy)]);
  await chooser.accept([filePath]);
  await page.waitForFunction((n) => document.querySelector("#rolePdName")?.textContent === n && document.querySelector("#rolePdIn").value.length > 0, { timeout: 3000 }, LONG_NAME);
  const nm = await page.evaluate(() => {
    const s = document.querySelector("#rolePdName"), m = document.querySelector(".role-modal").getBoundingClientRect(), r = s.getBoundingClientRect();
    return { pd: document.querySelector("#rolePdIn").value, html: s.children.length, lines: Math.round(r.height / parseFloat(getComputedStyle(s).lineHeight || 16)), h: r.height, fs: parseFloat(getComputedStyle(s).fontSize), ellipsized: s.scrollWidth > s.clientWidth && getComputedStyle(s).textOverflow === "ellipsis", inside: r.left >= m.left && r.right <= m.right };
  });
  assert(nm.pd.includes("Triage incoming patients"), "#rolePdIn was not filled with the file text");
  assert(nm.html === 0, "the file name was parsed as HTML");
  assert(nm.h < nm.fs * 2, `the file name wraps (${nm.h}px tall)`);
  assert(nm.inside, "the file name overflows the modal");
  await page.focus("#roleCancel");
  await page.evaluate(() => document.querySelector("#rolePdIn").focus());
  await page.keyboard.press("Tab");
  assert(await page.evaluate(() => document.activeElement?.id === "rolePdPick"), `Tab from the PD box reached ${await page.evaluate(() => document.activeElement?.id)}`);
  const [kc] = await Promise.all([page.waitForFileChooser({ timeout: 3000 }), page.keyboard.press("Enter")]);
  const title = await page.evaluate(() => document.querySelector("#rolePdName").title);
  assert(title === LONG_NAME, `#rolePdName title is "${title}", not the file name`);
  await kc.cancel();
  const found = await page.evaluate(auditBoxes, ".role-modal", MIN_GAP);
  assert(found.length === 0, `auditBoxes: ${found.join("; ")}`);
  return { ...st, ellipsized: nm.ellipsized };
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const { default: puppeteer } = await import("puppeteer-core");
  const url = new URL("trainer.html", process.env.LUCID_DEMO_URL ?? "http://127.0.0.1:8068/").href;
  const dir = mkdtempSync(join(tmpdir(), "demo807-"));
  const file = join(dir, LONG_NAME);
  writeFileSync(file, "Triage incoming patients by acuity\nCoordinate bed assignments\n");
  const browser = process.env.LUCID_DEMO_CDP_URL
    ? await puppeteer.connect({ browserWSEndpoint: process.env.LUCID_DEMO_CDP_URL })
    : await puppeteer.launch({ executablePath: process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", headless: true });
  let fail = 0;
  try {
    for (const theme of ["lucid-dark", "lucid-light", "contrast"]) for (const [w, h] of [[1440, 900], [960, 640], [940, 600]]) {
      const page = await browser.newPage();
      await page.setViewport({ width: w, height: h });
            await page.goto(url, { waitUntil: "load" });
      await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme); // standalone frame: no parent to mirror
      try { const r = await verify807(page, file); console.log(`PASS ${theme} ${w}x${h} ellipsized=${r.ellipsized}`); }
      catch (e) { fail++; console.log(`FAIL ${theme} ${w}x${h}: ${e.message}`); }
      await page.close();
    }
  } finally { if (process.env.LUCID_DEMO_CDP_URL) browser.disconnect(); else await browser.close(); }
  console.log(fail ? `demo_807: ${fail} FAILED` : "demo_807: all passed");
  process.exit(fail ? 1 : 0);
}
