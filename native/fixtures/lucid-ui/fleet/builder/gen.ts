// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden cases for the Rust builder rules (native/crates/lucid-ui/src/areas/fleet/builder). Runs the TS pure
// functions under TZ=UTC (the port's wall clock) and writes golden.tsv: fn, expected, args... tab-separated.
// Regenerate: TZ=UTC bun native/fixtures/lucid-ui/fleet/builder/gen.ts

import { describeSchedule, nextRun } from "../../../../../desktop/renderer/agent_schedule.ts";
import { resolveAgentTierModel } from "../../../../../desktop/renderer/agent_flow.ts";

if (new Date(0).getTimezoneOffset() !== 0) throw new Error("run with TZ=UTC");
const rows: string[] = [];
const row = (...cols: string[]): void => { rows.push(cols.join("\t")); };
const NOW = Date.UTC(2026, 10, 23, 10, 0);

const crons = ["0 9 * * 1-5", "*/15 * * * *", "5 */2 * * *", "0 9 1,15 * *", "0 9 * * 0,6", "0 0 29 2 *", "0 9 31 * *",
  "30 7 * * 7", "0 9 1 * 1", "@daily", "@hourly", "@weekly", "0 9 * 2-4 *", "10-20/5 3 * * *", "0 25 * * *", "bad", "0 9 * * 1-5/2",
  "59 23 31 12 *", "0 0 * * *", "0 14 2 12 *"];
for (const c of crons) {
  row("nextRun", String(nextRun(c, NOW) ?? "none"), c);
  row("describe", describeSchedule(c, false, NOW), c, "0");
  row("describe", describeSchedule(c, true, NOW), c, "1");
}

const ids = ["anthropic/claude-opus-4-8", "anthropic/claude-opus-5", "anthropic/claude-opus-5-5", "anthropic/claude-fable-5.1",
  "anthropic/claude-fable-5-2026-09-20", "anthropic/claude-sonnet-5", "anthropic/claude-haiku-10", "anthropic/claude-mythos-6",
  "openai-codex/gpt-5.6-luna", "openai-codex/gpt-6-astra", "openai-codex/gpt-6-sol", "openai/gpt-6", "openai/gpt-10-mini",
  "openai/gpt-11-fast", "openai/gpt-o3", "openai/o4-mini", "google/gemini-4-pro", "google/gemini-4-argon", "google/gemini-3.5-flash",
  "google/gemini-4-hydrogen", "xai/grok-4.7", "openrouter/anthropic/claude-opus-5", "asksage-google/google-claude-opus-5",
  "openai/text-embed-3", "openai/codex-auto-review", "local/claude-opus-5", "anthropic/claude-opus-5-fast", "openai/gpt-5-nano"];
const opts = ids.map((value) => ({ value }));
for (const cur of ids) for (const tier of ["regular", "max"] as const)
  row("tier", resolveAgentTierModel(opts, cur, tier) ?? "none", cur, tier);

await Bun.write(new URL("./golden.tsv", import.meta.url), rows.join("\n") + "\n");
