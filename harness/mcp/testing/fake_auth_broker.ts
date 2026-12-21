// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/mcp/testing/fake_auth_broker.ts - the QA fake omp's `auth-broker login <provider>`, for real-UI demos
// (demo_p_acct_2.mjs). Never used by the product.
//
// It behaves like omp's broker where LUCID can see it: prints a sign-in URL (so `startOauthBroker` resolves) and
// a paste prompt, then waits on stdin as long as the user takes in the browser. The demo answers through LUCID's
// own `/api/auth/oauth-code` route, standing in for the browser:
//   land <identity_key>   write a fresh OAuth row for that identity into the isolated vault and exit 0,
//                         exactly what a successful omp login leaves behind (then LUCID's exit handler runs);
//   anything else         print an error and exit 1, writing nothing (a sign-in that failed).

import { Database } from "bun:sqlite";
import { mkdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const provider = process.argv[process.argv.indexOf("login") + 1] ?? "unknown";
// A loopback discard port, never a real provider: the browser tab this opens must not reach anyone's sign-in page.
console.log(`Open this URL in your browser to sign in: http://127.0.0.1:9/lucid-qa-oauth?provider=${provider} `);
console.log("Paste the authorization code (or full redirect URL):");

let buf = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk: string) => {
  buf += chunk;
  const nl = buf.indexOf("\n");
  if (nl < 0) return;
  const answer = buf.slice(0, nl).trim();
  const identity = /^land (\S+)$/.exec(answer)?.[1];
  if (!identity) {
    console.error("Error: Authorization failed: the code was rejected (invalid_grant)");
    process.exit(1);
  }
  const dir = join(homedir(), ".omp", "agent");
  mkdirSync(dir, { recursive: true });
  const db = new Database(join(dir, "agent.db"));
  try {
    db.exec("PRAGMA busy_timeout = 2000");
    db.query("INSERT INTO auth_credentials (provider, credential_type, data, identity_key, updated_at) VALUES (?, 'oauth', ?, ?, ?)")
      .run(provider, JSON.stringify({ type: "oauth", access: `qa-${identity}`, refresh: `qa-${identity}-r`, expires: 0 }), identity, Math.floor(Date.now() / 1000));
  } finally { db.close(); }
  console.log("Signed in.");
  process.exit(0);
});
