// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

export const escapeHtml = value => String(value).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
export function safeUrl(value) {
  const url = new URL(value);
  if (!['https:', 'http:'].includes(url.protocol) || url.username || url.password) throw new Error('Source URL must be credential-free HTTP(S)');
  return url.href;
}
export function validateReport(data) {
  const text = (v, name) => { if (typeof v !== 'string' || !v.trim() || v.length > 8000) throw new Error(`${name} must be nonempty text under 8001 characters`); };
  if (!data || typeof data !== 'object') throw new Error('Report must be an object');
  for (const key of ['title', 'summary', 'recommendation', 'checkedAt']) text(data[key], key);
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/.test(data.checkedAt) || !Number.isFinite(Date.parse(data.checkedAt))) throw new Error('checkedAt must be an ISO timestamp');
  if (!/^[A-Z]{3}$/.test(data.currency)) throw new Error('currency must be an ISO currency code');
  try { new Intl.NumberFormat('en-US', { style: 'currency', currency: data.currency }).format(0); } catch { throw new Error('Unsupported currency'); }
  if (typeof data.illustrative !== 'boolean') throw new Error('illustrative must explicitly be true or false');
  if (!Array.isArray(data.offers) || data.offers.length < 1 || data.offers.length > 100) throw new Error('Supply 1 to 100 offers');
  for (const [i, offer] of data.offers.entries()) {
    if (!offer || typeof offer !== 'object') throw new Error(`Invalid offer ${i}`);
    for (const key of ['product', 'retailer', 'seller', 'variant', 'availability', 'returns', 'notes']) text(offer[key], `offers[${i}].${key}`);
    safeUrl(offer.url);
    for (const key of ['price', 'shipping', 'tax']) if (offer[key] !== null && (typeof offer[key] !== 'number' || !Number.isFinite(offer[key]) || offer[key] < 0 || offer[key] > 1e9)) throw new Error(`${key} must be a nonnegative number or null (unknown)`);
    if (!Number.isInteger(offer.quantity) || offer.quantity < 1 || offer.quantity > 1000) throw new Error('quantity must be 1 to 1000');
  }
  if (!Array.isArray(data.caveats) || !data.caveats.every(v => typeof v === 'string' && v.trim() && v.length <= 8000)) throw new Error('caveats must be a text array');
  if (JSON.stringify(data).includes('\u2014')) throw new Error('Use American English and hyphens, not em dashes');
  return data;
}
export function renderReport(input) {
  const d = validateReport(input);
  const money = n => n === null ? 'Unknown' : new Intl.NumberFormat('en-US', {style:'currency', currency:d.currency}).format(n);
  const total = o => [o.price,o.shipping,o.tax].some(n => n === null) ? null : o.price * o.quantity + o.shipping + o.tax;
  const complete = d.offers.map(total).filter(n => n !== null);
  const best = complete.length ? Math.min(...complete) : null;
  const rows = d.offers.map(o => `<tr><td><strong>${escapeHtml(o.product)}</strong><small>${escapeHtml(o.variant)} / Qty ${o.quantity}</small></td><td><a href="${escapeHtml(safeUrl(o.url))}" rel="noopener noreferrer">${escapeHtml(o.retailer)}</a><small>Seller: ${escapeHtml(o.seller)}</small></td><td>${money(o.price)}</td><td>${money(o.shipping)}</td><td>${money(o.tax)}</td><td class="total">${money(total(o))}</td><td>${escapeHtml(o.availability)}<small>${escapeHtml(o.returns)}</small></td></tr>`).join('\n');
  const cards = d.offers.map(o => `<article class="offer"><span class="eyebrow">${escapeHtml(o.retailer)}</span><h3>${escapeHtml(o.product)}</h3><p>${escapeHtml(o.notes)}</p><a href="${escapeHtml(safeUrl(o.url))}" rel="noopener noreferrer">View source &rarr;</a></article>`).join('\n');
  const replacements = {TITLE:escapeHtml(d.title), STATUS:d.illustrative ? 'ILLUSTRATIVE / NOT LIVE PRICES' : 'RESEARCH SNAPSHOT / NOT A PRICE GUARANTEE', SUMMARY:escapeHtml(d.summary), CHECKED:escapeHtml(d.checkedAt), COUNT:String(d.offers.length), BEST:money(best), RECOMMENDATION:escapeHtml(d.recommendation), ROWS:rows, CARDS:cards, CAVEATS:d.caveats.map(c => `<li>${escapeHtml(c)}</li>`).join('')};
  const template = readFileSync(new URL('../assets/report-template.html', import.meta.url), 'utf8');
  return template.replace(/\{\{([A-Z]+)\}\}/g, (_, key) => replacements[key] ?? '');
}
export function generateReport(inputPath, outputPath) {
  const html = renderReport(JSON.parse(readFileSync(inputPath, 'utf8')));
  mkdirSync(dirname(resolve(outputPath)), {recursive:true});
  writeFileSync(outputPath, html, 'utf8');
  return resolve(outputPath);
}
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const [, , input, output] = process.argv;
    if (!input || !output) throw new Error('Usage: generate-report.mjs input.json output.html');
    console.log(generateReport(input, output));
  } catch (e) { console.error(e.message); process.exitCode = 1; }
}
