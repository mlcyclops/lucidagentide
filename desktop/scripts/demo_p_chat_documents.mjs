// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Run only against start_qa_fleet.mjs with an isolated Edge profile. The browser can copy the
// path but cannot launch an application. The desktop handoff is exercised in chat_document.test.ts.
// LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:<qa>/ node desktop/scripts/demo_p_chat_documents.mjs
import assert from 'node:assert/strict';
import { readFileSync, mkdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { auditBoxes, MIN_GAP } from './demo_p_spacing_1.mjs';

const prompt = '[script document-link]';
const modal = 'dialog.chat-document[open]';
const gates = '#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button';
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

export async function verifyDocumentLinks(page, base, shots, before = false) {
  const url = new URL(base);
  assert.equal(url.hostname, '127.0.0.1');
  const fleet = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${url.port}`, 'fleet.json'), 'utf8'));
  assert.equal(fleet.url, url.href);
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(await (await fetch(base)).text())?.[1];
  assert(token);
  const api = async (path, body) => {
    const r = await fetch(new URL(path, base), { method: body ? 'POST' : 'GET', headers: { 'x-lucid-token': token, 'content-type': 'application/json' }, body: body && JSON.stringify(body) });
    assert(r.ok, `${path} returned ${r.status}`);
    return (await r.json()).data;
  };
  const events = [], errors = [];
  if (shots) mkdirSync(shots, { recursive: true });
  const script = await (await fetch(new URL('app.js', base))).text();
  assert.equal(script.includes('Copy the document path?'), !before, 'Unexpected served renderer');
  assert.equal(script.includes('Open a document outside this workspace?'), !before);
  page.on('pageerror', e => errors.push(e.message));
  page.on('request', req => {
    if (new URL(req.url()).pathname === '/api/chat/file-link') events.push(JSON.parse(req.postData()));
  });
  const shot = name => shots && page.screenshot({ path: join(shots, name + '.png') });
  const point = selector => page.evaluate(sel => {
    for (const node of document.querySelectorAll(sel)) {
      const rect = node.getBoundingClientRect();
      const x = rect.x + rect.width / 2, y = rect.y + rect.height / 2;
      if (rect.width && node.contains(document.elementFromPoint(x, y))) return { x, y };
    }
  }, selector);
  const click = async sel => {
    const until = Date.now() + 15000;
    do {
      const pos = await point(sel);
      if (pos) { await page.mouse.click(pos.x, pos.y); return; }
      await pause(100);
    } while (Date.now() < until);
    throw Error(`Missing or covered: ${sel}`);
  };
  const check = async (tag, scope, cwd, laneId) => {
    const link = `${scope} a[href*="Quarterly"]`;
    await page.waitForSelector(link, { visible: true, timeout: 30000 });
    if (!laneId) await page.waitForFunction(sel => document.querySelector(sel)?.closest('.msg')?.innerText.includes('Done'), {}, link);
    await page.$eval(link, a => a.scrollIntoView({ block: 'center' }));
    const expected = join(dirname(cwd), 'Outside reports', 'Quarterly report #1.pdf');
    const start = events.length;
    await click(link);
    if (before) {
      await page.waitForSelector('#toasts .toast.warn', { visible: true, timeout: 5000 });
      await shot('before');
      assert.equal(await page.$(modal), null);
      return;
    }
    await page.waitForSelector(modal, { visible: true, timeout: 6000 });
    await page.evaluate(async s => Promise.all(document.querySelector(s).getAnimations().map(a => a.finished)), modal);
    assert.equal(await page.$eval(`${modal} code`, n => n.textContent), expected);
    assert.equal(events.length, start + 1);
    assert.equal(events.at(-1).laneId, laneId);
    assert.equal(events.at(-1).confirmedPath, undefined);
    assert.equal(await page.evaluate(() => document.activeElement.textContent), 'Cancel');
    for (const sel of ['button[autofocus]', 'button.ok']) assert(await point(`${modal} ${sel}`), `${tag}: ${sel} covered`);
    assert.deepEqual(await page.evaluate(auditBoxes, modal, MIN_GAP), [], tag);
    assert(await page.$eval(modal, n => {
      const box = n.getBoundingClientRect();
      return box.left >= 0 && box.top >= 0 && box.right <= innerWidth && box.bottom <= innerHeight && n.scrollWidth <= n.clientWidth + 1 && n.querySelector('code').scrollWidth <= n.querySelector('code').clientWidth + 1;
    }), `${tag}: overflow`);
    await shot(tag);
    await page.keyboard.press('Escape');
    await page.waitForSelector(modal, { hidden: true });
    assert(await page.$eval(link, a => a === document.activeElement), `${tag}: focus did not return`);
    await page.keyboard.press('Enter');
    await page.waitForSelector(modal, { visible: true });
    await click(`${modal} button[autofocus]`);
    await page.waitForSelector(modal, { hidden: true });
    assert.equal(events.length, start + 2, 'Cancellation must not ask for a file');
    assert(await point(link), `${tag}: Escape dismissed the host`);
    await click(link);
    await page.waitForSelector(modal, { visible: true });
    await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(() => document.activeElement.textContent), 'Copy path');
    await page.keyboard.press('Enter');
    await page.waitForSelector(modal, { hidden: true });
    assert.equal(events.length, start + 3);
    assert(events.slice(start).every(e => e.laneId === laneId && e.confirmedPath === undefined));
    // Override only after the gesture: a permission override also changes normal clipboard writes.
    const context = page.browserContext();
    await context.overridePermissions(url.origin, ['clipboard-read']);
    try {
      assert(await page.evaluate(async path => await navigator.clipboard.readText() === path, expected), `${tag}: wrong clipboard path`);
    } finally { await context.clearPermissionOverrides(); }
    console.log('PASS', tag, 'path, owner, hit testing, keyboard, spacing, cancel and Copy path');
  };
  const laneRoot = join(fleet.root, 'home', 'separate', 'lane');
  mkdirSync(laneRoot, { recursive: true });
  let laneId;
  try {
    for (const [theme, width, height] of [['lucid-dark', 1500, 950], ['lucid-light', 1000, 720]]) {
      await api('/api/settings', { theme, role: 'developer', skip: true, tourSeen: true, govconCui: false });
      await page.setViewport({ width, height });
      await page.goto(new URL('?vizScript=1', base).href, { waitUntil: 'domcontentloaded' });
      await page.waitForSelector('#input');
      await page.waitForFunction(t => document.documentElement.dataset.theme === t, {}, theme);
      for (let quiet = 0, tries = 0; quiet < 18; ++tries) {
        assert(tries < 60, 'Onboarding did not finish');
        const control = await point(gates);
        if (control) { await page.mouse.click(control.x, control.y); quiet = 0; } else quiet++;
        await pause(350);
      }
      await click('#input');
      await page.keyboard.type(prompt);
      await page.keyboard.press('Enter');
      await check(theme + '-main', '#thread .msg .text', fleet.workspace);
      if (before) return;
      if (!laneId) {
        const spawned = await api('/api/fleet/spawn', { name: 'qa-documents', cwd: laneRoot });
        laneId = spawned.lane.id;
        const end = Date.now() + 60000;
        while (!(await api('/api/fleet/status')).lanes.some(l => l.id === laneId && l.status === 'awaiting-input')) {
          assert(Date.now() < end, 'Lane not ready');
          await pause(350);
        }
        await api('/api/fleet/queue', { laneId, text: prompt });
      }
      await click('#ctFleet');
      await page.waitForSelector('#fleetDock:not([hidden]), #orbitView [data-orbit-grid]', { visible: true });
      if (await point('#orbitView [data-orbit-grid]')) await click('#orbitView [data-orbit-grid]');
      const card = `#fleetDock .fleet-card[data-lane="${laneId}"] .fleet-md`;
      await page.waitForSelector(card, { visible: true });
      await pause(600);
      for (const docked of [true, false]) {
        const handle = await point('#fleetDock .share-dock-title');
        assert(handle);
        const dx = await page.$eval('#fleetDock', (e, right) => {
          const r = e.getBoundingClientRect();
          return right ? innerWidth - r.right : (innerWidth - r.width) / 2 - r.left;
        }, docked);
        await page.mouse.move(handle.x, handle.y);
        await page.mouse.down();
        await page.mouse.move(handle.x + dx, handle.y, { steps: 10 });
        await page.mouse.up();
        assert.equal(await page.$eval('#fleetDock', el => el.classList.contains('snap-right')), docked);
        await check(theme + (docked ? '-docked' : '-floating'), card, laneRoot, laneId);
      }
      await click('#fleetDock [data-dock-min]');
      await click('#ctViz');
      await page.waitForSelector('#vizView [data-viz-ledger]', { visible: true, timeout: 30000 });
      const panel = '#vizView [data-viz-panel]';
      for (let i = 0; i < 24 && !await page.$(`${panel}:not([hidden]) .fleet-md`); i++) {
        const box = await page.evaluate(id => window.__vizProbe?.nodes?.().find(n => n.id === id)?.box, laneId);
        if (box) await page.mouse.click(box.x, box.y);
        await pause(600);
      }
      await check(theme + '-worlds', panel + ' .fleet-md', laneRoot, laneId);
    }
    assert.deepEqual(errors, []);
  } finally {
    if (laneId) await api('/api/fleet/remove', { laneId });
  }
}

if (process.argv[1]?.endsWith('demo_p_chat_documents.mjs')) {
  const { default: puppeteer } = await import('puppeteer-core');
  const browser = await puppeteer.connect({ browserURL: process.env.LUCID_DEMO_BROWSER_URL });
  const page = await browser.newPage();
  try { await verifyDocumentLinks(page, process.env.LUCID_DEMO_URL, process.env.LUCID_DEMO_SHOTS); }
  finally { await page.close(); await browser.disconnect(); }
}
