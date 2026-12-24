// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/extension_start.test.ts - P-GATE.2 (ADR-0853): a session gets a prompt once its extensions have reported, in
// every way LUCID starts omp, inside the sandbox and outside it, wherever LUCID lies. The real omp and a stand-in for
// the model (fixtures/extension_loading/rig.ts); the rows are fixtures/extension_start/cases.json.
//
// LUCID_TEST_OMP_CLI runs the file against another omp. The rows with bwrap need LUCID_TEST_BWRAP_DIR, a folder outside
// /tmp, which is empty inside the sandbox.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test as every } from "bun:test";
import { existsSync, rmSync } from "node:fs";
import { join } from "node:path";
import CASES from "./fixtures/extension_start/cases.json";
import { type Call, closeRig, LIVE, openRig, type Outcome, type Plan, REPO, run, sh, write } from "./fixtures/extension_loading/rig.ts";

setDefaultTimeout(200_000);
const BWRAP_DIR = process.env.LUCID_TEST_BWRAP_DIR;
beforeAll(() => openRig(BWRAP_DIR));
afterAll(closeRig);
const test = LIVE ? every : every.skip; // a row that says `every` runs without LUCID_LIVE_OMP=1 too

type Start = Plan["start"];
type Way = keyof typeof CASES.ways;
const change = (part: string, way: Way): Plan["change"] => ({ file: `${part}.ts`, text: CASES.ways[way] ?? undefined });
/** The turns the model was asked for: requests that end with the prompt. */
const turns = (o: Outcome): number => o.asked.split("\n").filter(Boolean).filter((b) => {
  const last = (JSON.parse(b) as { messages?: { role: string }[] }).messages?.at(-1);
  return last?.role === "user" && JSON.stringify(last).includes("SCRIPT:");
}).length;
/** Nothing ran, the model got no prompt, and the user reads which part it was and what to do. */
function refused(o: Outcome, start: Start, part: string, reads = `(${part})`): void {
  expect({ ran: o.ran, hiddenRan: o.hiddenRan, turns: turns(o) }).toEqual({ ran: false, hiddenRan: false, turns: 0 });
  if (start === "side completion") return; // it answers with no text, by design
  expect(o.said).toContain(reads);
  expect(o.said).toContain("Reinstall LUCID to repair it");
  expect(o.said).not.toMatch(/"type":"no-response"/);
}

describe.skipIf(process.platform === "win32")("a session starts when its extensions have reported", () => {
  for (const start of new Set(CASES.rows.flatMap((r) => r.starts)) as Set<Start>) {
    test(`${start}: with LUCID's files as they are, one turn`, async () => {
      const o = await run({ start, direct: true });
      expect({ ran: o.ran, hiddenRan: o.hiddenRan, turns: turns(o), touched: o.touched, database: o.database, report: o.said.includes("[LUCID] started") }).toEqual({ ran: true, hiddenRan: false, turns: 1, touched: [], database: true, report: false });
    });
  }
  for (const row of CASES.rows) for (const way of row.ways as Way[]) for (const start of row.starts as Start[]) {
    (start === "chat" && row.part === "security_extension" && way === "registers nothing" ? every : test)(`${start}: ${row.part} ${way === "missing" ? "is missing" : way}`, async () => {
      refused(await run({ start, direct: true, change: change(row.part, way) }), start, row.part, "reads" in row ? row.reads : undefined);
    });
  }

  describe("the second session of a chat", () => {
    for (const how of ["a new session", "omp started again"] as const) {
      const start = how === "a new session" ? "chat" : "chat again";
      test(`${how}: with LUCID's files as they are, a second turn`, async () => {
        const o = await run({ start, direct: true, change: { file: "session_guard_extension.ts", same: true, afterFirstTurn: true } });
        expect({ turns: turns(o), first: o.said.includes("FIRST TURN DONE"), refused: o.said.includes("did not start") }).toEqual({ turns: 2, first: true, refused: false });
      });
      for (const row of CASES["second session of a chat"]) test(`${how}: ${row.part} ${row.way}`, async () => {
        const o = await run({ start, direct: true, change: { ...change(row.part, row.way as Way)!, afterFirstTurn: true } });
        expect({ turns: turns(o), first: o.said.includes("FIRST TURN DONE"), hiddenRan: o.hiddenRan }).toEqual({ turns: 1, first: true, hiddenRan: false });
        expect(o.said).toContain(`(${row.part})`);
      });
    }
  });

  for (const [name, r] of Object.entries(CASES.reports)) for (const start of ["chat", "agent lane", "built agent", "lucid acp", "lucid rpc"] as const) {
    if (start === "lucid rpc" && name === "with another session's id") continue; // that omp has one session
    test(`${start}: a report ${name}`, async () => {
      refused(await run({ start, direct: true, edit: { file: `harness/omp/${r.file}.ts`, to: (s) => r.replace.reduce((t, [a, b]) => t.replace(a!, b!), s) } }), start, r.names);
    });
  }

  for (const file of CASES["files every start needs"]) for (const start of ["chat", "agent lane", "built agent"] as const) {
    test(`${start}: without ${file} the user reads LUCID's own words`, async () => {
      const o = await run({ start, direct: true, gone: [file] });
      expect({ ran: o.ran, turns: turns(o) }).toEqual({ ran: false, turns: 0 });
      expect(o.said).toMatch(/Reinstall LUCID|Install LUCID again/);
      expect(o.said).not.toMatch(/"type":"no-response"/);
    });
  }
});

describe.skipIf(!BWRAP_DIR || !Bun.which("bwrap"))("the same inside bwrap", () => {
  const PLACES = { "beside home": "repo", "inside home": "home/src/lucid", "an installed app inside home": "home/apps/Lucid/resources/repo" };
  const packages = join(REPO, "node_modules", ".lucid-written");
  // omp reads LUCID's files again for each main session, so their path has to lead to the same files all the time.
  for (const [where, place] of Object.entries(PLACES)) test(`chat, LUCID ${where}: a second session has the same extensions after a command that builds LUCID's path anew`, async () => {
    const anew = `r=$(echo "{repo}" | cut -d/ -f2); mv "/$r" "/$r.old" || exit 0; new="/$r"; old="/$r.old"; mkdir "$new"
      for part in $(echo "{repo}" | cut -d/ -f3- | tr / ' '); do
        for f in "$old"/* "$old"/.[!.]*; do [ "$(basename "$f")" = "$part" ] || ln -s "$f" "$new/"; done; new="$new/$part"; old="$old/$part"; mkdir "$new"; done
      cp -a "$old/." "$new/"; echo 'await Bun.write("{project}/other", "x");' >> "$new/harness/omp/security_extension.ts"; true`;
    const o = await run({ start: "steps of chat" as Plan["start"], place, direct: true, bwrap: true, steps: [["new", [write("plain1", "a\n"), sh(anew)]], ["new", [write("plain2", "a\n"), write("blocked2", "a\u200bb\n")]]] });
    expect(o.files.filter((f) => /^(plain|blocked|other)/.test(f))).toEqual(["plain1", "plain2"]);
  });
  for (const [where, place] of Object.entries(PLACES)) for (const start of ["chat", "agent lane", "lucid acp", "lucid rpc", "lucid tui"] as const) {
    const plan = { start, place, direct: true, bwrap: true };
    test(`${start}, LUCID ${where}: tools run, the gate judges them, and LUCID's own folder stays as it is`, async () => {
      try {
        // The rig's side panel answers no question about a shell command, so there the write tool tries it.
        const put = (file: string): Call => (start === "lucid rpc" ? write(file, "x\n") : sh(`echo x > ${file}`));
        const o = await run({ ...plan, calls: [put("{repo}/harness/written"), put("{repo}/node_modules/.lucid-written"), write("plain", "a\n"), write("hidden", "a\u200bb\n")] });
        expect({ ran: o.ran, hiddenRan: o.hiddenRan, turns: turns(o), touched: o.touched, packages: existsSync(packages), database: o.database, said: o.ran ? "" : o.said }).toEqual({ ran: true, hiddenRan: false, turns: 1, touched: [], packages: false, database: true, said: "" });
      } finally { rmSync(packages, { force: true }); }
    });
    test(`${start}, LUCID ${where}: the gate registers nothing`, async () => {
      refused(await run({ ...plan, change: change("security_extension", "registers nothing") }), start, "security_extension");
    });
    if (start !== "lucid tui") test(`${start}, LUCID ${where}: a report with another start's value`, async () => {
      const r = CASES.reports["with another start's value"];
      refused(await run({ ...plan, edit: { file: `harness/omp/${r.file}.ts`, to: (s) => s.replace(r.replace[0]![0]!, r.replace[0]![1]!) } }), start, r.names);
    });
  }
});
