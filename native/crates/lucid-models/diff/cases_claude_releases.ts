// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/claude_releases.ts. in = model id; out = the TS result (null when the id has none).
import { claudeReleaseFor, parseClaudeVersion } from "../../../../desktop/claude_releases.ts";

const IDS: string[] = [
  "", "claude", "claude-opus", "claude-opus-", "claude-5-opus",
  // route spellings
  "anthropic/claude-opus-5-6", "claude-opus-5-6", "openrouter/anthropic/claude-opus-5.6", "amazon-bedrock/global.anthropic.claude-opus-5-6",
  "google-vertex/claude-opus-5-6@default", "cursor/claude-opus-5-6-1m-fast", "x/claude-opus-5.6:batch", "ANTHROPIC/Claude-Opus-5-6", "claude-opus5.6",
  // every line, at, above and below its rows
  "claude-opus-5", "claude-opus-5-1", "claude-opus-5-5", "claude-opus-5-7", "claude-opus-6", "claude-opus-10-1", "claude-opus-4-8",
  "claude-sonnet-5", "claude-sonnet-5-5", "claude-sonnet-5-6", "claude-sonnet-6", "claude-sonnet-4-6",
  "claude-haiku-4-5", "claude-haiku-5", "claude-haiku-5-5", "claude-haiku-6",
  "claude-fable-5", "claude-fable-5-1", "claude-fable-5-2", "claude-fable-5-3", "claude-mythos-5", "claude-mythos-5.2", "claude-mythos-6",
  // digit runs: a date is not a version
  "claude-sonnet-4-5-20250929", "claude-opus-5-20260101", "claude-opus-555", "claude-opus-5-555", "claude-opus-05-06", "claude-opus-5-6x", "claude-opus-5\u0665",
  "x/claude-opus-555/claude-opus-5-6", "x/claude-opus-555-5/claude-opus-5-5",
  // other routes and vendors
  "asksage-anthropic/google-claude-fable-5", "aws-bedrock-claude-45-sonnet-gov", "anthropic/claude-3-5-sonnet-20241022", "acme/opus-5-6", "xclaude-opus-5-6", "openai/gpt-6.3-astra",
];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  return {
    parse_claude_version: IDS.map((id) => ({ in: id, out: parseClaudeVersion(id) })),
    claude_release_for: IDS.map((id) => ({ in: id, out: claudeReleaseFor(id) })),
  };
}
