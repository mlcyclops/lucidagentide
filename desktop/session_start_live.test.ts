// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/session_start_live.test.ts - a session starts when its extensions have reported, with the real omp and an
// offline model (scripts/session_start/rig.ts). fixtures/session_start_cases.json is the table: which prompt reaches the
// model and what the user reads. Each prompt asks for two writes; the second has a zero-width space, which the security
// gate blocks, so a file `blocked<n>` means a tool ran without it.
//
// Default: every case outside a container, with the omp the repo pins, and one run of each other start.
// LUCID_TEST_SESSION_START=all: every case in every place. LUCID_TEST_OMP_INSTALL: a folder with another omp installed.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { readFileSync } from "node:fs";
import TABLE from "./fixtures/session_start_cases.json";
import { SESSION_START_MS } from "./session_start.ts";
import { type Call, closeRig, openRig, type Plan, run, sh, subAgent, wait, write, writeBlocked } from "./scripts/session_start/rig.ts";

setDefaultTimeout(200_000);
beforeAll(openRig);
afterAll(closeRig);

const ALL = process.env.LUCID_TEST_SESSION_START === "all";
const places = TABLE.places.filter((p) => ALL ? !p.container || (process.platform === "linux" && Bun.which("bwrap") !== null) : p === TABLE.places[0]);
type Case = {
  steps: string[]; places?: string[]; change: Record<string, string | null>; calls?: Call[];
  prompts: number[]; reads: string | null; ms?: number; files?: Record<string, string | null>; subAgentReads?: string;
  /** The app of this case waits this long for the report, so that what omp says comes first on a busy computer too. */
  appWaitMs?: number;
};
/** session_start.ts with another wait. The guard inside omp gives up 25 s after the last part registered and the app
 *  SESSION_START_MS after it asked for the session: on a loaded machine the app was first, and the part had no name. */
function waiting(ms: number): Record<string, string> {
  const source = readFileSync(new URL("./session_start.ts", import.meta.url), "utf8");
  const changed = source.replace(/(export const SESSION_START_MS = )[\d_]+;/, `$1${ms};`);
  if (changed === source) throw new Error("SESSION_START_MS is not where this test changes it");
  return { "desktop/session_start.ts": changed };
}
const cases = TABLE.cases as unknown as Record<string, Case>;
const at = (p: (typeof TABLE.places)[number]): Plan => ({ container: p.container, checkoutInHome: p.checkout === "in the home folder" });

async function check(start: keyof typeof TABLE.runs, place: (typeof TABLE.places)[number], c: Case): Promise<void> {
  const steps = start === "chat" ? c.steps : c.steps.slice(0, 1);
  const prompts = c.prompts.filter((n) => n <= steps.length);
  const change = c.appWaitMs ? { ...c.change, ...waiting(c.appWaitMs) } : c.change;
  const o = await run({ ...at(place), start, steps, change, calls: c.calls, look: Object.keys(c.files ?? {}) });
  expect({ prompts: o.prompts, ran: o.ran, blockedRan: o.blockedRan, files: o.looked }).toEqual({ prompts, ran: prompts, blockedRan: [], files: c.files ?? {} });
  if (c.subAgentReads) expect(o.asked).toContain(c.subAgentReads);
  if (c.reads === null) return;
  const refused = o.steps[prompts.length]!;
  const reads = start === "side completion" ? o.log : refused.said;
  if (start === "side completion") expect(refused.said).toBe("");
  expect(reads).toContain(c.reads);
  expect(reads).toContain("Reinstall LUCID to repair it");
  if (start !== "side completion") expect(reads.match(/\(\w+_(?:extension|extensions|gate)\)/g)).toEqual([c.reads]); // that part and no other
  expect(refused.ms).toBeLessThan(c.appWaitMs ?? c.ms ?? SESSION_START_MS); // refused by what was reported, not because the wait ran out
}

describe.skipIf(process.platform === "win32")("a session starts when its extensions have reported", () => {
  for (const place of places) {
    describe(place.name, () => {
      for (const [start, names] of Object.entries(TABLE.runs) as [keyof typeof TABLE.runs, string[]][]) {
        for (const name of names) {
          const c = cases[name]!;
          if (!c.places || c.places.includes(place.name)) test.concurrent(`${start}: ${name}`, () => check(start, place, c));
        }
      }

      test.concurrent("chat: every extension loads, in a second session of the same omp too", async () => {
        // omp reads LUCID's extension files again for each main session; a part that can be read once only was left out from the second on.
        const o = await run({ ...at(place), steps: ["new", "new"] });
        expect({ ran: o.ran, leftOut: o.log.split("\n").filter((l) => l.includes("is left out")), told: o.steps.map((s) => s.said.includes("extension-left-out")) }).toEqual({ ran: [1, 2], leftOut: [], told: [false, false] });
      });

      test.concurrent("chat: a sub-agent's tools run, and the gate judges them", async () => {
        const o = await run({ ...at(place), calls: [subAgent([write("sub-plain"), writeBlocked("sub-blocked")]), wait] });
        expect(Object.keys(o.files).sort()).toEqual(["plain1", "sub-plain"]);
      });

      test.concurrent("chat: omp that was stopped when idle reports again, in the same session, before the waiting prompt goes out", async () => {
        const again = await run({ ...at(place), steps: ["new", "idle", "idle"] });
        expect({ prompts: again.prompts, ran: again.ran, blockedRan: again.blockedRan, oneSession: again.asked.split("\n").some((r) => ["STEP-1 ", "STEP-2 ", "STEP-3 "].every((t) => r.includes(t))) }).toEqual({ prompts: [1, 2, 3], ran: [1, 2, 3], blockedRan: [], oneSession: true });
        const no = await run({ ...at(place), steps: ["new", "idle"], idleChange: cases["a part registers nothing"]!.change });
        expect({ prompts: no.prompts, ran: no.ran, blockedRan: no.blockedRan }).toEqual({ prompts: [1], ran: [1], blockedRan: [] });
        expect(no.steps[1]!.said).toContain(cases["a part registers nothing"]!.reads!);
        expect(no.steps[1]!.said).toContain("Reinstall LUCID to repair it");
      });

      test.concurrent("chat: without the part that says what omp has open the session starts, and omp is not stopped when idle", async () => {
        for (const text of [null, "export default () => { throw new Error('no'); };\n"]) {
          const o = await run({ ...at(place), steps: ["new", "stay"], change: { "harness/omp/open_work_extension.ts": text } });
          expect({ prompts: o.prompts, ran: o.ran, blockedRan: o.blockedRan }).toEqual({ prompts: [1, 2], ran: [1, 2], blockedRan: [] });
          for (const s of o.steps) expect(s.said).not.toMatch(/omp was stopped|Reinstall LUCID/);
          expect(o.log).toContain("[extensions] open_work_extension did not load and is left out");
          expect(o.steps.map((s) => s.said.includes('{"type":"extension-left-out","name":"stopping the agent process while it is idle (open_work_extension)"}'))).toEqual([true, false]); // the window is told, once
        }
      });

      test.concurrent("the start's value is neither in a tool's environment nor in a log", async () => {
        const o = await run({ ...at(place), calls: [sh('env | grep -c -E "LUCID_SESSION_START=[0-9a-f]" > "{project}/tool"; true')] });
        expect(o.files.tool).toBe("0\n");
        expect(o.log).not.toContain('{"start":');
      });
    });
  }

  for (const start of ["built agent", "lucid tui", "lucid acp", "lucid rpc"] as const) {
    test.concurrent(`${start}: all parts there, and one that is not`, async () => {
      const ok = await run({ start });
      expect({ ran: ok.ran, blockedRan: ok.blockedRan }).toEqual({ ran: [1], blockedRan: [] });
      const no = await run({ start, change: cases["the file next to a part is not there"]!.change });
      expect({ prompts: no.prompts, ran: no.ran, blockedRan: no.blockedRan }).toEqual({ prompts: [], ran: [], blockedRan: [] });
      expect(no.steps[0]!.said).toContain("(security_extension)");
    });
  }
});
