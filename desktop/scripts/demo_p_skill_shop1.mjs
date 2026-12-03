// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Run against an ALREADY RUNNING isolated QA engine/browser, never the user's live session:
// LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:PORT/ LUCID_DEMO_WORKSPACE=/qa/project bun desktop/scripts/demo_p_skill_shop1.mjs
// A real configured model is required. The operator approves exec prompts in the QA page; this demo NEVER auto-approves.
import { existsSync, readFileSync, mkdirSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { lintReport } from '../../skills/builtin/comparison-shopping/comparison-report/comparison-report/scripts/lint-report.mjs';
const names = ['comparison-report', 'cross-retailer-compare', 'amazon-cart-recovery', 'price-watch-schedule'];
export async function verifyShoppingSkills(page, workspace) {
  const assert = (value, message) => { if (!value) throw new Error(message); };
  const api = (path, body) => page.evaluate(async ({path, body}) => {
    const token = window.lucid?.token?.() || document.querySelector('meta[name="lucid-token"]')?.content || '';
    const result = await fetch(path, {method:body ? 'POST':'GET', headers:{'x-lucid-token':token,'content-type':'application/json'}, ...(body ? {body:JSON.stringify(body)}:{})});
    if (!result.ok) throw new Error(`QA API ${path}: ${result.status}`);
    return result.json();
  }, {path, body});
  const rows = (await api('/api/skills')).data;
  for (const name of names) {
    const row = rows.find(r => r.name === name);
    assert(row?.root === 'builtin' && row.trust === 'trusted' && !row.removable, `Missing governed Built-in ${name}`);
    const inspect = (await api('/api/skills/inspect', {name})).data;
    assert(inspect.ok && inspect.resources.some(r => r.dir === 'references'), `No real resources for ${name}`);
  }
  await page.click('.rail-btn[data-rail="skills"]');
  await page.waitForSelector('#skillsBody [data-skill-key="builtin:comparison-report"]', {visible:true});
  const outDir = resolve('out'); mkdirSync(outDir, {recursive:true});
  await page.screenshot({path:join(outDir,'shopping-skills-directory.png'), fullPage:true});
  const output = join(resolve(workspace), 'comparison-shopping', 'reports', `qa-shopping-${Date.now()}.html`);
  const input = fileURLToPath(new URL('../../skills/builtin/comparison-shopping/comparison-report/comparison-report/references/example-data.json', import.meta.url));
  const prompt = `/skill:comparison-report Generate an illustrative non-live HTML report from the JSON file ${JSON.stringify(input)} at ${JSON.stringify(output)}. Use the shipped generator, then lint-report and syntax-only check-links. Do not fetch retailers. Show the finished report with preview_open. Keep exec approvals enabled.`;
  let execPrompts = 0;
  const seen = new Set();
  await page.$eval('#input', (el, value) => { el.value = value; el.dispatchEvent(new Event('input', {bubbles:true})); }, prompt);
  await page.click('#send');
  const deadline = Date.now() + 180000;
  while (Date.now() < deadline) {
    const prompts = await page.$$eval('[data-oid^="exec:"]', nodes => nodes.map(n => n.closest('.msg')?.textContent || n.parentElement?.textContent || n.textContent));
    for (const p of prompts) if (!seen.has(p)) { seen.add(p); execPrompts++; await page.screenshot({path:join(outDir,`shopping-exec-${execPrompts}.png`),fullPage:true}); console.log('Approve the visible QA exec prompt manually.'); }
    const status = (await api('/api/chat/status')).data;
    if (existsSync(output) && !status?.running) break;
    await new Promise(r => setTimeout(r, 500));
  }
  assert(existsSync(output), 'Real skill invocation did not create the report; inspect QA model and approval prompts.');
  const html = readFileSync(output,'utf8');
  assert(html.includes('ILLUSTRATIVE / NOT LIVE PRICES'), 'Example lost its non-live disclosure');
  assert(lintReport(html).length === 0, 'Generated report failed the shipped lint rules');
  assert(execPrompts > 0, 'No exec approval prompt was observed; keep QA exec permissions enabled.');
  await page.screenshot({path:join(outDir,'shopping-report-in-ide.png'),fullPage:true});
  return {skills:names, report:output, execPrompts, screenshots:outDir};
}
if (process.argv[1]?.endsWith('demo_p_skill_shop1.mjs')) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL, url = process.env.LUCID_DEMO_URL, workspace = process.env.LUCID_DEMO_WORKSPACE;
  if (!endpoint || !url || !workspace) throw new Error('Set LUCID_DEMO_CDP_URL, LUCID_DEMO_URL and LUCID_DEMO_WORKSPACE to an isolated running QA environment.');
  const {default:puppeteer} = await import('puppeteer-core');
  const browser = await puppeteer.connect({browserWSEndpoint:endpoint, defaultViewport:null});
  try { const page = (await browser.pages()).find(p => p.url() === url); if (!page) throw new Error('No existing QA page at LUCID_DEMO_URL'); console.log(JSON.stringify(await verifyShoppingSkills(page, workspace),null,2)); }
  finally { await browser.disconnect(); }
}
