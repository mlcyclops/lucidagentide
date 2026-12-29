// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The original desktop/repo_collect.ts for native/crates/lucid-workspace/tests/diff_repo_collect.rs:
// `bun repo_collect_ts.ts <{selection, options} as JSON>` prints `RESULT <{acts, events, listed} as JSON>`: the
// report's activities and audit events, then the picker. Settings, HOME and PATH come from the environment.
// Needs no node_modules.

import { collectRepoActivity, listReportRepos } from "../../../desktop/repo_collect.ts";

const { selection, options } = JSON.parse(process.argv[2]!);
const events: unknown[] = [];
const acts = await collectRepoActivity(selection, options, (e) => { events.push(e); });
const listed = await listReportRepos();
// Awaited: `process.exit` cuts a `process.stdout.write` that a pipe has not taken yet.
await Bun.write(Bun.stdout, `\nRESULT ${JSON.stringify({ acts, events, listed })}\n`);
process.exit(0);
