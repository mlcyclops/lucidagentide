// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The local https servers of native/crates/lucid-workspace/tests/ts_report_copy.rs, as in
// desktop/report_copy.test.ts: `bun report_copy_server.ts <root>` serves the repositories in <root>/srv through git
// http-backend (`/auth/` asks for u:pw-1, `/moved/` redirects to a second server, `/gone/` is not there), writes what
// reaches the second server to <root>/asked.log, prints `READY <port>` and ends when its stdin does. The certificate is
// <root>/cert.pem. The process environment is the one git runs with. Needs openssl and no node_modules.

import { appendFileSync } from "node:fs";
import { join } from "node:path";

const root = process.argv[2]!;
const ssl = Bun.spawnSync(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "key.pem", "-out", "cert.pem", "-days", "1",
  "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1"], { cwd: root, stdout: "ignore", stderr: "ignore" });
if (!ssl.success) throw new Error("openssl made no certificate");
const tls = { cert: Bun.file(join(root, "cert.pem")), key: Bun.file(join(root, "key.pem")) };

const other = Bun.serve({ port: 0, hostname: "127.0.0.1", tls, fetch: (req) => { appendFileSync(join(root, "asked.log"), `${req.url}\n`); return new Response("no", { status: 404 }); } });
const server = Bun.serve({
  port: 0, hostname: "127.0.0.1", tls,
  async fetch(req) {
    const u = new URL(req.url);
    if (u.pathname.startsWith("/moved/")) return new Response(null, { status: 302, headers: { location: `https://127.0.0.1:${other.port}${u.pathname.slice(6)}${u.search}` } });
    if (u.pathname.startsWith("/gone/")) return new Response("no", { status: 404 });
    if (u.pathname.startsWith("/auth/")) {
      if (req.headers.get("authorization") !== `Basic ${btoa("u:pw-1")}`) return new Response("no", { status: 401, headers: { "www-authenticate": 'Basic realm="x"' } });
      u.pathname = u.pathname.slice(5);
    }
    const p = Bun.spawn(["git", "http-backend"], {
      env: {
        ...process.env, GIT_PROJECT_ROOT: join(root, "srv"), GIT_HTTP_EXPORT_ALL: "1", PATH_INFO: u.pathname, QUERY_STRING: u.search.slice(1), REQUEST_METHOD: req.method,
        CONTENT_TYPE: req.headers.get("content-type") ?? "", GIT_PROTOCOL: req.headers.get("git-protocol") ?? "", HTTP_CONTENT_ENCODING: req.headers.get("content-encoding") ?? "",
      },
      stdin: req.method === "POST" ? new Uint8Array(await req.arrayBuffer()) : "ignore", stdout: "pipe", stderr: "ignore",
    });
    const out = Buffer.from(await new Response(p.stdout).arrayBuffer());
    const end = out.indexOf("\r\n\r\n");
    const headers = new Headers(out.subarray(0, end).toString().split("\r\n").map((l): [string, string] => [l.slice(0, l.indexOf(":")), l.slice(l.indexOf(":") + 1).trim()]));
    const status = Number.parseInt(headers.get("status") ?? "200", 10);
    headers.delete("status");
    return new Response(out.subarray(end + 4), { status, headers });
  },
});
process.stdout.write(`READY ${server.port}\n`);
for await (const _ of Bun.stdin.stream()) { /* until the test is gone */ }
process.exit(0);
