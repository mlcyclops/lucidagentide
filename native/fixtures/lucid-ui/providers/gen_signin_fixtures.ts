// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for the Rust port of desktop/oauth_failure.ts oauthFailureHint (hub_signin.rs).
// Run from the repo root: bun native/fixtures/lucid-ui/providers/gen_signin_fixtures.ts
// Writes signin.json (inputs + the TS outputs) next to this file.

import { oauthFailureHint } from "../../../../desktop/oauth_failure.ts";

const messages = [
  "",
  "boom",
  "requires GOOGLE_CLOUD_PROJECT",
  "Set google_cloud_project first",
  "No Cloud project found",
  "no cloud PROJECT here",
  "cloudproject",
  "invalid_grant",
];
const cases = messages.map((message) => ({ message, hint: oauthFailureHint(message) }));
await Bun.write(`${import.meta.dir}/signin.json`, JSON.stringify({ oauthFailureHint: cases }, null, 2) + "\n");
