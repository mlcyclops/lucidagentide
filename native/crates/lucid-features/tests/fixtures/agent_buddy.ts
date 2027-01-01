// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/ts_agent_buddy.rs: runs the real desktop module over the route bodies and cases
// read from stdin, with fakes built from each case's script, and prints every result and every call it made.

import { BUDDY_SYSTEM, parseBuddyReply, parseBuddyRequest, suggestForBuddy, type BuddyDeps, type BuddyRequest } from "../../../../../desktop/agent_buddy_service.ts";

type Read = { ok?: unknown; err?: boolean };
interface Script {
  fleet?: Read; transcripts?: Record<string, Read>; tails?: Record<string, Read>;
  current?: string | null;
  scan?: { contains: string; block?: boolean; throws?: boolean }[];
  pin?: { ok: boolean; model?: string; error?: string };
  completion?: { text?: string; error?: string };
}
interface Case { name: string; req: BuddyRequest; deps?: Script }

async function run(c: Case) {
  const s = c.deps ?? {};
  const trace: unknown[] = [];
  const read = (what: unknown[], spec: Read | undefined): unknown => {
    trace.push(what);
    if (spec?.err) throw new Error("made-up read failure");
    return spec?.ok ?? null;
  };
  const deps: BuddyDeps = {
    fleetStatus: async () => read(["fleet"], s.fleet),
    laneTranscript: (id) => read(["transcript", id], s.transcripts?.[id]),
    currentSessionId: () => { trace.push(["current"]); return s.current ?? null; },
    sessionTail: (id) => read(["tail", id], s.tails?.[id]),
    scan: async (text) => {
      trace.push(["scan", text]);
      const rule = s.scan?.find((r) => text.includes(r.contains));
      if (rule?.throws) throw new Error("made-up scanner failure");
      return { block: rule?.block ?? false, reason: "" };
    },
    pinModel: () => s.pin ?? { ok: true, model: "anthropic/claude-sonnet-5" },
    complete: async (system, user, model) => {
      trace.push(["complete", system, user, model ?? null]);
      if (s.completion?.error !== undefined) throw new Error(s.completion.error);
      return s.completion?.text ?? "";
    },
    now: () => 0,
  };
  return { reply: await suggestForBuddy(c.req, deps), trace };
}

const input = (await Bun.stdin.json()) as { cases?: Case[]; bodies?: unknown[]; replies?: string[] };
const cases = [];
for (const c of input.cases ?? []) cases.push(await run(c));
process.stdout.write(JSON.stringify({
  system: BUDDY_SYSTEM,
  cases,
  bodies: (input.bodies ?? []).map((b) => parseBuddyRequest(b)),
  replies: (input.replies ?? []).map((r) => parseBuddyReply(r)),
}));
