// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
export function lintReport(html) {
  const issues = [];
  for (const [pattern, message] of [[/\u2014/u, 'Em dash is not permitted'], [/<script\b|\son[a-z]+\s*=/i, 'Executable content is not permitted'], [/<(?:iframe|form|object|embed|base)\b/i, 'Active embedded content is not permitted'], [/(?:src|href)\s*=\s*["']\s*(?:javascript:|data:|file:)/i, 'Unsafe URL scheme'], [/<(?:link|img|video|audio)\b|@import|url\s*\(/i, 'External assets are not permitted'], [/\{\{[A-Z]+\}\}/, 'Unfilled template token'], [/\b(colour|favourite|optimise|organise)\b/i, 'Use American English']]) if (pattern.test(html)) issues.push(message);
  if (!/<html lang="en">/.test(html) || !/<meta[^>]+Content-Security-Policy/.test(html) || !/<title>[^<]+<\/title>/.test(html)) issues.push('Missing language, CSP, or title');
  if (!html.includes('No order has been placed.')) issues.push('Missing no-order disclosure');
  return issues;
}
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try { if (!process.argv[2]) throw new Error('Usage: lint-report.mjs report.html'); const issues = lintReport(readFileSync(process.argv[2], 'utf8')); if (issues.length) throw new Error(issues.join('\n')); console.log('Report lint: clean'); } catch (e) { console.error(e.message); process.exitCode = 1; }
}
