// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/session_start_live.test.ts - P-GATE.2 (ADR-0853): the shared table fixtures/session_start_cases.json, with the
// real omp (fixtures/extension_loading/rig.ts). It says which prompts of a session reach the model when one of LUCID's
// files is not as shipped, and what the user reads. LUCID_TEST_OMP_CLI names another omp; the places with a container
// need bwrap and LUCID_TEST_BWRAP_DIR, a folder outside /tmp.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test as every } from "bun:test";
import CASES from "./fixtures/session_start_cases.json";
import { type Call, closeRig, COPY, LIVE, openRig, type Plan, run, write, ZERO_WIDTH } from "./fixtures/extension_loading/rig.ts";

setDefaultTimeout(300_000);
const BWRAP_DIR = process.env.LUCID_TEST_BWRAP_DIR;
beforeAll(() => openRig(BWRAP_DIR));
afterAll(closeRig);
const test = LIVE ? every : every.skip; // a row that says `every` runs without LUCID_LIVE_OMP=1 too

interface Case { steps: string[]; places?: string[]; change: Record<string, string | null>; calls?: Call[]; prompts: number[]; reads: string | null; ms?: number; files?: Record<string, string | null>; subAgentReads?: string }
const cases = CASES.cases as unknown as Record<string, Case>;
/** The table's names for the folders, in the rig's words. */
const here = <T,>(x: T): T => JSON.parse(JSON.stringify(x).replaceAll("{lucid}", COPY)) as T;

describe.skipIf(process.platform === "win32")("when a session gets a prompt", () => {
  for (const place of CASES.places) describe.skipIf(place.container && (!BWRAP_DIR || !Bun.which("bwrap")))(place.name, () => {
    for (const [kind, names] of Object.entries(CASES.runs)) for (const name of names) {
      const c = cases[name]!;
      if (c.places && !c.places.includes(place.name)) continue;
      test(`${kind}: ${name}`, async () => {
        const steps = kind === "chat" ? c.steps : c.steps.slice(0, 1);
        const files = here(c.files ?? {});
        const o = await run({
          start: `steps of ${kind}` as Plan["start"], direct: true, bwrap: place.container,
          place: place.checkout === "in the home folder" ? "home/src/lucid" : "repo",
          steps: steps.map((step, i) => [step, [write(`plain${i + 1}`, "a\n"), write(`blocked${i + 1}`, `a${ZERO_WIDTH}b\n`), ...here(c.calls ?? [])]]),
          look: Object.keys(files),
          edit: Object.entries(c.change).flatMap(([file, text]) => (text === null ? [] : [{ file, to: () => text }])),
          without: Object.entries(c.change).flatMap(([file, text]) => (text === null ? [file] : [])),
        });
        const heard = o.said.split("\n").filter((l) => l && !/^\{"type":"(block|status|auto-approved)"/.test(l)).join("\n"); // the gate's blocks and a lane's own events
        const arrived = c.prompts.filter((n) => n <= steps.length);
        expect({ files: o.files.filter((f) => /^(plain|blocked)/.test(f)), asked: o.asked.includes("SCRIPT:"), said: c.reads ? "" : heard }).toEqual({ files: arrived.map((n) => `plain${n}`), asked: arrived.length > 0, said: "" });
        if (c.reads) expect(kind === "side completion" ? o.log : o.said).toContain(c.reads);
        if (c.ms) expect(Math.max(...o.took)).toBeLessThan(c.ms);
        for (const [file, text] of Object.entries(files)) expect([file, o.seen[file]![1]]).toEqual([file, text === "as before" ? o.seen[file]![0] : text]);
        if (c.subAgentReads) expect(o.asked).toContain(c.subAgentReads);
      });
    }
  });
});
