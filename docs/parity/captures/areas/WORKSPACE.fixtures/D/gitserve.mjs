// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Local dumb-http git server for WsD's clone walks (run: node gitserve.mjs [port], default 18431).
// /<repo>.git/* serves the bare repos under served/; anything under /private/ answers 401 like a private repo.
import { createServer } from "node:http";
import { createReadStream, statSync } from "node:fs";
import { join, normalize } from "node:path";
const D = "/home/alex/laparity-captures/WORKSPACE/fixtures/D/served";
const port = Number(process.argv[2] ?? 18431);
createServer((req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  if (path.startsWith("/private/")) { res.writeHead(401, { "WWW-Authenticate": 'Basic realm="git"', "Content-Length": 0 }); return res.end(); }
  const file = normalize(join(D, path));
  if (!file.startsWith(D)) { res.writeHead(403); return res.end(); }
  try { if (!statSync(file).isFile()) throw 0; } catch { res.writeHead(404); return res.end(); }
  res.writeHead(200); createReadStream(file).pipe(res);
}).listen(port, "127.0.0.1", () => console.log(`git server on http://127.0.0.1:${port}/`));
