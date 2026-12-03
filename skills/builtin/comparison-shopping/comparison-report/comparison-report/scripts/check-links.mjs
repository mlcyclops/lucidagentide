// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { safeUrl } from './generate-report.mjs';

/** Syntax validation only. This module performs no network requests. */
export function checkReportLinks(html) {
  const links = [...new Set([...html.matchAll(/href="([^"]+)"/g)].map(m => m[1].replace(/&amp;/g, '&')))];
  if (!links.length) throw new Error('No source links');
  return links.map(safeUrl);
}
export function parseLinkArgs(args) {
  if (args.length !== 1 || !args[0] || args[0].startsWith('-')) throw new Error('Usage: check-links.mjs report.html (syntax only; no flags)');
  return args[0];
}
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const path = parseLinkArgs(process.argv.slice(2));
    for (const url of checkReportLinks(readFileSync(path, 'utf8'))) console.log('Syntax only (not fetched): ' + url);
  } catch (e) { console.error(e.message); process.exitCode = 1; }
}
