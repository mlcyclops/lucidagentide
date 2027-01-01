// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/ts_ask_lucid_service.rs: runs the real desktop modules over the cases read from
// stdin, with fakes built from each case's script, and prints every reply and every call it made.

import { parseQuestion, sanitizeHistory } from "../../../../../desktop/ask_lucid.ts";
import { answerAskLucid, editableImageCount, normalizeUserImages, providerErrorStatus, USER_IMAGES_NOTE, type AskDeps, type AskExtras } from "../../../../../desktop/ask_lucid_service.ts";
import { normalizeShot, shotDecision, SHOT_NOTE, type ShotDecisionInput } from "../../../../../desktop/ask_lucid_shot.ts";

type Read = { ok?: unknown; err?: boolean };
type Pin = { ok: true; model?: string } | { ok: false; error: string };
interface Script {
  fleet?: Read; orbit?: Read; knowledge?: Read; sessions?: Read;
  transcripts?: Record<string, Read>; tails?: Record<string, Read>;
  current?: string | null;
  scan?: { contains: string; block?: boolean; reason?: string; throws?: boolean }[];
  pin?: Pin;
  modelUsed?: string;
  /** `text` answers, `error` throws, `line` is a provider's error line (omp hands it back as the text). */
  completions?: { text?: string; error?: string; line?: string }[];
  visionRefused?: boolean;
}
interface Case { name: string; question: string; history?: unknown; extras?: AskExtras; deps?: Script }

async function run(c: Case) {
  const s = c.deps ?? {};
  const trace: unknown[] = [];
  let clock = 1_800_000_000_000;
  let completions = 0;
  const read = (what: unknown[], spec: Read | undefined): unknown => {
    trace.push(what);
    if (spec?.err) throw new Error("made-up read failure");
    return spec?.ok ?? null;
  };
  const deps: AskDeps = {
    fleetStatus: async () => read(["fleet"], s.fleet),
    orbit: () => read(["orbit"], s.orbit),
    knowledge: async (q) => read(["knowledge", q], s.knowledge),
    laneTranscript: (id) => read(["transcript", id], s.transcripts?.[id]),
    sessions: async () => read(["sessions"], s.sessions),
    sessionTail: (id) => read(["tail", id], s.tails?.[id]),
    currentSessionId: () => { trace.push(["current"]); return s.current ?? null; },
    scan: async (text) => {
      trace.push(["scan", text]);
      const rule = s.scan?.find((r) => text.includes(r.contains));
      if (rule?.throws) throw new Error("made-up scanner failure");
      return { block: rule?.block ?? false, reason: rule?.reason ?? "" };
    },
    pinModel: () => s.pin ?? { ok: true, model: "anthropic/claude-haiku-5" },
    modelUsed: () => s.modelUsed,
    onPhase: (phase, model) => { trace.push(["phase", phase, model ?? null]); },
    complete: async (system, user, model, images) => {
      trace.push(["complete", system, user, model ?? null, images ?? []]);
      const next = s.completions?.[completions++] ?? { text: "" };
      if (next.error !== undefined) throw new Error(next.error);
      return next.line ?? next.text ?? "";
    },
    visionRefused: (model) => { trace.push(["visionRefused", model ?? null]); return s.visionRefused ?? false; },
    noteVisionRefused: (model) => { trace.push(["noteVisionRefused", model ?? null]); },
    onLockdownBlock: (reason) => { trace.push(["lockdown", reason]); },
    now: () => (clock += 7),
  };
  const reply = await answerAskLucid(c.question, sanitizeHistory(c.history), deps, c.extras ?? {});
  return { reply, trace };
}

interface Pure { shots?: unknown[]; decisions?: ShotDecisionInput[]; lines?: string[]; histories?: unknown[]; questions?: unknown[]; images?: unknown[] }

const input = (await Bun.stdin.json()) as { cases?: Case[]; pure?: Pure };
const cases = [];
for (const c of input.cases ?? []) cases.push(await run(c));
const p = input.pure ?? {};
process.stdout.write(JSON.stringify({
  shotNote: SHOT_NOTE,
  userImagesNote: USER_IMAGES_NOTE,
  cases,
  shots: (p.shots ?? []).map((r) => normalizeShot(r)),
  decisions: (p.decisions ?? []).map((d) => shotDecision(d)),
  lines: (p.lines ?? []).map((l) => providerErrorStatus(l)),
  histories: (p.histories ?? []).map((h) => sanitizeHistory(h)),
  questions: (p.questions ?? []).map((q) => parseQuestion(q)),
  images: (p.images ?? []).map((i) => ({ sent: normalizeUserImages(i), editable: editableImageCount(i) })),
}));
