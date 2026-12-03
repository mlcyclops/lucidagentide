// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { statSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { spawn } from 'node:child_process';
try {
  const path = resolve(process.argv[2] || '');
  if (!process.argv[2] || !/\.html?$/i.test(path) || !statSync(path).isFile()) throw new Error('Usage: open-report.mjs existing-report.html [--external]');
  if (!process.argv.includes('--external')) console.log(JSON.stringify({tool:'preview_open', arguments:{path}}));
  else {
    const url = pathToFileURL(path).href;
    const [cmd, args] = process.platform === 'win32' ? ['rundll32.exe', ['url.dll,FileProtocolHandler', url]] : process.platform === 'darwin' ? ['open', [url]] : ['xdg-open', [url]];
    const child = spawn(cmd, args, {stdio:'inherit'}); child.on('error', e => { console.error(e.message); process.exitCode = 1; }); child.on('exit', code => { process.exitCode = code ?? 1; });
  }
} catch (e) { console.error(e.message); process.exitCode = 1; }
