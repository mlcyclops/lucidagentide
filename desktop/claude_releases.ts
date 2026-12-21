// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/claude_releases.ts
//
// P-MODEL.13 (ADR-0837): the ONE table of Claude releases LUCID has reviewed, and the rule that lets the
// next release work before anyone edits it. Anthropic names every model `claude-<line>-<major>[-<minor>]`
// (Models overview, 2026-12-21: `claude-opus-5-6`, `claude-sonnet-5-6`, `claude-haiku-5-5`), and omp lists a
// new one the day it ships: its Anthropic provider reads models.dev and, with a credential, Anthropic's own
// GET /v1/models, and it adopts the Claude Code version a new model requires from the API's rejection. So the
// only LUCID-side work a release used to need was hand-written rows: a price, a context window, a picker card
// and a default-ladder regex, each pinned to one version. Those now read this table, and an id NEWER than the
// newest row of its line inherits that row (Opus 5.7 is estimated as Opus 5.6) until a row is added for it.
// Inheritance is only ever WITHIN a line: an Opus never takes a Sonnet's row, and nothing here compares
// versions across vendors (the P-MODEL.2 rule against cross-family digit racing still holds).
//
// PURE, DOM-free and shared by the renderer (pricing, context ring, hover cards) and tools/session_metrics.

/** A Claude model line. Anthropic's Models API names the same thing `line` (opus, sonnet, haiku, ...). */
export type ClaudeLine = "opus" | "sonnet" | "haiku" | "fable" | "mythos";

export interface ClaudeVersion { line: ClaudeLine; major: number; minor: number }

export interface ClaudeRelease extends ClaudeVersion {
  /** USD per 1M input / output tokens at the base (shortest-context) rate. */
  inPerM: number;
  outPerM: number;
  /** Context window in tokens. */
  ctx: number;
}

// One row per reviewed release, from Anthropic's Models overview (platform.claude.com/docs/en/models/overview,
// read 2026-12-21) and omp's bundled catalog. Cache rates are not carried: Price has no cache fields. A line's
// FIRST row is its floor: an id below it matches nothing here and falls to the caller's older rules (Opus 4.x
// keeps its own price row and context entries, for example). Add a row when a release changes a number;
// a release that keeps its predecessor's numbers needs none.
export const CLAUDE_RELEASES: readonly ClaudeRelease[] = [
  { line: "opus", major: 5, minor: 0, inPerM: 5, outPerM: 25, ctx: 1_000_000 },
  { line: "opus", major: 5, minor: 5, inPerM: 4, outPerM: 20, ctx: 1_000_000 },
  { line: "opus", major: 5, minor: 6, inPerM: 4, outPerM: 20, ctx: 1_000_000 }, // 2026-12-21
  { line: "sonnet", major: 5, minor: 5, inPerM: 2, outPerM: 10, ctx: 1_000_000 },
  { line: "sonnet", major: 5, minor: 6, inPerM: 2, outPerM: 10, ctx: 1_000_000 }, // 2026-12-21
  // Haiku 5.5 bills $0.50/$2.50 above 100K input tokens; the base rate is the estimate.
  { line: "haiku", major: 5, minor: 5, inPerM: 0.10, outPerM: 0.50, ctx: 1_000_000 },
  { line: "fable", major: 5, minor: 0, inPerM: 10, outPerM: 50, ctx: 1_000_000 },
  { line: "fable", major: 5, minor: 1, inPerM: 10, outPerM: 50, ctx: 1_000_000 },
  { line: "fable", major: 5, minor: 2, inPerM: 8, outPerM: 40, ctx: 1_000_000 },
  { line: "mythos", major: 5, minor: 0, inPerM: 10, outPerM: 50, ctx: 1_000_000 },
  { line: "mythos", major: 5, minor: 1, inPerM: 10, outPerM: 50, ctx: 1_000_000 },
  { line: "mythos", major: 5, minor: 2, inPerM: 8, outPerM: 40, ctx: 1_000_000 },
];

// `claude-<line>` then a major and an optional one- or two-digit minor, on every route spelling: the API's
// `claude-opus-5-6`, the aggregators' `anthropic/claude-opus-5.6`, Bedrock's `global.anthropic.claude-opus-5-6`
// and Vertex's `claude-opus-5-6@default`. `(?!\d)` ends each number, so a dated snapshot
// (`claude-sonnet-4-5-20250929`, `claude-opus-5-20260101`) reads as its version and never as minor 20.
// A suffix after the version (`-fast`, `-mini`, `:batch`) is the caller's business, not a different line.
// `claude-` must start the id or follow `/` or `.`: the AskSage gov gateway's `google-claude-fable-5` is a
// different route with its own 200K window and is deliberately not read as a first-party release.
const ID_RE = /(?:^|[/.])claude-(opus|sonnet|haiku|fable|mythos)-?(\d{1,2})(?!\d)(?:[-.](\d{1,2})(?!\d))?/;

/** The line and version a Claude model id names, or null when it is not a `claude-<line>-<version>` id. */
export function parseClaudeVersion(id: string): ClaudeVersion | null {
  const m = ID_RE.exec((id || "").toLowerCase());
  if (!m) return null;
  return { line: m[1] as ClaudeLine, major: Number(m[2]), minor: m[3] === undefined ? 0 : Number(m[3]) };
}

/** Negative when `a` is the older version, positive when newer, 0 when equal. Same line assumed. */
export function cmpClaudeVersion(a: ClaudeVersion, b: ClaudeVersion): number {
  return a.major - b.major || a.minor - b.minor;
}

/** The newest candidate of `v`'s line at or below `v`, or null when the line has none that low. */
export function newestAtOrBelow<T extends ClaudeVersion>(v: ClaudeVersion, candidates: readonly T[]): T | null {
  let best: T | null = null;
  for (const c of candidates) {
    if (c.line !== v.line || cmpClaudeVersion(c, v) > 0) continue;
    if (!best || cmpClaudeVersion(c, best) > 0) best = c;
  }
  return best;
}

/** The reviewed release whose numbers apply to `id`: its own row, else the newest earlier row of its line
 *  (so a release newer than the table inherits the line's latest numbers). Null for non-Claude ids and for
 *  versions below the line's first row. */
export function claudeReleaseFor(id: string): ClaudeRelease | null {
  const v = parseClaudeVersion(id);
  return v ? newestAtOrBelow(v, CLAUDE_RELEASES) : null;
}

/** "Claude Opus 5.6" for a parsed version (minor 0 reads "Claude Opus 5"). */
export function claudeVersionLabel(v: ClaudeVersion): string {
  return `Claude ${v.line[0]!.toUpperCase()}${v.line.slice(1)} ${v.major}${v.minor ? `.${v.minor}` : ""}`;
}
