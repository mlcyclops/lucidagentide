// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/claude_releases.test.ts
//
// P-MODEL.13 (ADR-0837): the Claude release table and its inheritance rule. The point of the table is that
// the NEXT release works before anyone edits it, so most cases here are ids no row names yet.

import { describe, expect, test } from "bun:test";
import { claudeReleaseFor, claudeVersionLabel, parseClaudeVersion } from "./claude_releases.ts";
import { ctxWindow } from "../tools/session_metrics.ts";

describe("parseClaudeVersion", () => {
  test("reads the line and version on every route spelling omp lists", () => {
    for (const id of ["anthropic/claude-opus-5-6", "claude-opus-5-6", "openrouter/anthropic/claude-opus-5.6",
                      "amazon-bedrock/global.anthropic.claude-opus-5-6", "google-vertex/claude-opus-5-6@default",
                      "cursor/claude-opus-5-6-1m-fast", "vercel-ai-gateway/anthropic/claude-opus-5.6-batch"]) {
      expect(parseClaudeVersion(id)).toEqual({ line: "opus", major: 5, minor: 6 });
    }
    expect(parseClaudeVersion("anthropic/claude-opus-5")).toEqual({ line: "opus", major: 5, minor: 0 });
    expect(parseClaudeVersion("anthropic/claude-opus-6")).toEqual({ line: "opus", major: 6, minor: 0 });
  });
  test("a dated snapshot reads as its version, never as minor 20", () => {
    expect(parseClaudeVersion("anthropic/claude-sonnet-4-5-20250929")).toEqual({ line: "sonnet", major: 4, minor: 5 });
    expect(parseClaudeVersion("anthropic/claude-opus-5-20260101")).toEqual({ line: "opus", major: 5, minor: 0 });
  });
  test("non-Claude ids, the old `claude-3-5-sonnet` naming and the gov gateway's spellings are not parsed", () => {
    for (const id of ["openai/gpt-6.3-astra", "acme/opus-5-6", "anthropic/claude-3-5-sonnet-20241022", "aws-bedrock-claude-45-sonnet-gov",
                      "asksage-anthropic/google-claude-fable-5", "asksage-anthropic/google-claude-sonnet-5", ""]) {
      expect(parseClaudeVersion(id)).toBeNull();
    }
  });
  test("labels read the way Anthropic names the model", () => {
    expect(claudeVersionLabel({ line: "opus", major: 5, minor: 6 })).toBe("Claude Opus 5.6");
    expect(claudeVersionLabel({ line: "mythos", major: 5, minor: 0 })).toBe("Claude Mythos 5");
  });
});

describe("claudeReleaseFor", () => {
  test("a reviewed release gets its own row", () => {
    expect(claudeReleaseFor("anthropic/claude-opus-5-6")).toMatchObject({ major: 5, minor: 6, inPerM: 4, outPerM: 20, ctx: 1_000_000 });
    expect(claudeReleaseFor("anthropic/claude-opus-5")).toMatchObject({ major: 5, minor: 0, inPerM: 5, outPerM: 25 });
    expect(claudeReleaseFor("anthropic/claude-sonnet-5-6")).toMatchObject({ major: 5, minor: 6, inPerM: 2, outPerM: 10 });
  });
  test("a release newer than the table inherits its line's newest row", () => {
    expect(claudeReleaseFor("anthropic/claude-opus-5-7")).toMatchObject({ line: "opus", major: 5, minor: 6 });
    expect(claudeReleaseFor("anthropic/claude-opus-7-1")).toMatchObject({ line: "opus", major: 5, minor: 6 });
    expect(claudeReleaseFor("anthropic/claude-haiku-6")).toMatchObject({ line: "haiku", major: 5, minor: 5 });
    expect(claudeReleaseFor("anthropic/claude-mythos-5-3")).toMatchObject({ line: "mythos", major: 5, minor: 2 });
  });
  test("a version below its line's first row has no row, so older rules keep pricing it", () => {
    for (const id of ["anthropic/claude-opus-4-8", "anthropic/claude-sonnet-5", "anthropic/claude-sonnet-4-6", "anthropic/claude-haiku-4-5"]) {
      expect(claudeReleaseFor(id)).toBeNull();
    }
  });
});

describe("tools/session_metrics ctxWindow", () => {
  test("Claude 5.x windows come from the table, including a release with no row yet", () => {
    for (const id of ["anthropic/claude-opus-5-6", "claude-sonnet-5-6", "anthropic/claude-opus-5-7", "openrouter/anthropic/claude-sonnet-5.7"]) {
      expect(ctxWindow(id)).toBe(1_000_000);
    }
  });
  test("Haiku 4.5 keeps its 200K entry, and a gov gateway Claude id is not read as a 1M first-party release", () => {
    expect(ctxWindow("anthropic/claude-haiku-4-5")).toBe(200_000);
    expect(ctxWindow("asksage-anthropic/google-claude-fable-5")).toBe(200_000);
    expect(ctxWindow("acme/unknown-model")).toBe(200_000);
  });
});
