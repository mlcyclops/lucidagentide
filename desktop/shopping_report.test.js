// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { expect, test } from 'bun:test';
import { readFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { renderReport, validateReport, generateReport } from '../skills/builtin/comparison-shopping/comparison-report/comparison-report/scripts/generate-report.mjs';
import { lintReport } from '../skills/builtin/comparison-shopping/comparison-report/comparison-report/scripts/lint-report.mjs';
import { checkReportLinks, parseLinkArgs } from '../skills/builtin/comparison-shopping/comparison-report/comparison-report/scripts/check-links.mjs';
const examplePath = new URL('../skills/builtin/comparison-shopping/comparison-report/comparison-report/references/example-data.json', import.meta.url);
const example = () => JSON.parse(readFileSync(examplePath, 'utf8'));
test('real JSON input produces a self-contained labeled report with computed totals', () => {
  const html = renderReport(example());
  expect(html).toContain('ILLUSTRATIVE / NOT LIVE PRICES');
  expect(html).toContain('$42.12'); expect(html).toContain('$63.72'); expect(html).toContain('Unknown');
  expect(html).not.toMatch(/<script\b|<link\b|<img\b|\{\{[A-Z]+\}\}/i);
  expect(lintReport(html)).toEqual([]);
});
test('all data text and link attributes are escaped, never retailer HTML', () => {
  const data = example();
  data.title = '<script>alert("title")</script>';
  data.summary = '<img src=x>';
  data.offers[0].notes = '</article><script>bad()</script>';
  data.offers[0].url = 'https://example.com/?a=1&b="quoted"';
  const html = renderReport(data);
  expect(html).toContain('&lt;script&gt;'); expect(html).toContain('&lt;img src=x&gt;');
  expect(html).not.toContain('<script>'); expect(html).not.toContain('<img src=x>');
  expect(html).toContain('&amp;b=');
});
test('unsafe links, missing/invalid costs, invalid quantities and missing disclosures fail validation', () => {
  for (const url of ['javascript:alert(1)', 'data:text/html,bad', 'file:///etc/passwd', 'https://user:pass@example.com']) {
    const data = example(); data.offers[0].url = url; expect(() => validateReport(data)).toThrow();
  }
  for (const bad of [undefined, -1, NaN, Infinity, '12']) { const data = example(); data.offers[0].price = bad; expect(() => validateReport(data)).toThrow(); }
  for (const bad of [0, -1, 1.5, 1001]) { const data = example(); data.offers[0].quantity = bad; expect(() => validateReport(data)).toThrow(); }
  const missing = example(); delete missing.illustrative; expect(() => validateReport(missing)).toThrow();
  const invalidDate = example(); invalidDate.checkedAt = 'yesterday'; expect(() => validateReport(invalidDate)).toThrow();
  const dash = example(); dash.summary = 'bad\u2014punctuation'; expect(() => validateReport(dash)).toThrow();
});
test('generator writes actual output from a JSON file without mutating input', () => {
  const dir = mkdtempSync(join(tmpdir(), 'lucid-shopping-report-'));
  try {
    const before = readFileSync(examplePath, 'utf8');
    const out = generateReport(examplePath, join(dir, 'nested', 'report.html'));
    expect(readFileSync(out, 'utf8')).toContain('A better desk, without the guesswork');
    expect(readFileSync(examplePath, 'utf8')).toBe(before);
  } finally { rmSync(dir, {recursive:true, force:true}); }
});
test('link checks validate syntax without network access and reject every CLI flag', () => {
  const original = globalThis.fetch;
  globalThis.fetch = () => { throw new Error('Network access is forbidden'); };
  try {
    expect(checkReportLinks('<a href="https://target.com./x">x</a><a href="http://localhost/x">y</a>')).toEqual(['https://target.com./x', 'http://localhost/x']);
    expect(() => checkReportLinks('<a href="javascript:bad()">x</a>')).toThrow();
    expect(parseLinkArgs(['report.html'])).toBe('report.html');
    for (const args of [[], ['--live'], ['report.html', '--live'], ['report.html', '--unknown'], ['a.html', 'b.html']]) expect(() => parseLinkArgs(args)).toThrow();
  } finally { globalThis.fetch = original; }
});
test('lint rejects active HTML, external assets, unsafe schemes and unfilled template fields', () => {
  for (const bad of ['<script>alert(1)</script>', '<img src="https://bad.example/x">', '<a href="javascript:bad()">x</a>', '<iframe src="x"></iframe>', '{{TITLE}}']) expect(lintReport(bad).length).toBeGreaterThan(0);
});
