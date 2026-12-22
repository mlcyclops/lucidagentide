// Differential cases for desktop/run_ledger.ts. Records: { fn, input, output }.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  RUN_LEDGER_FILE,
  assessPreviousRun,
  freshLedger,
  markClean,
  parseLedger,
  readLedgerText,
  serializeLedger,
  withEngine,
  writeLedger,
  type RunLedger,
} from "../../../../../desktop/run_ledger.ts";

type Rec = { fn: string; input: unknown; output: unknown };

const base = freshLedger({ mainPid: 4000, mainStartedAt: 1_790_000_000_000, port: 5319, appVersion: "2.3.0" });
const engine = { pid: 4100, startedAt: 1_790_000_001_234, exe: "C:\\app\\bin\\lucid-engine.exe" };
const bad = (patch: Record<string, unknown>): string => JSON.stringify({ ...base, ...patch });
const without = (key: string): string => { const o: Record<string, unknown> = { ...base }; delete o[key]; return JSON.stringify(o); };

const TEXTS: (string | null)[] = [
  null,
  "",
  "   ",
  "null",
  "[]",
  "42",
  "\"str\"",
  "{\"version\":1,\"mainPid\":",
  serializeLedger(base),
  serializeLedger(withEngine(base, engine)),
  serializeLedger(markClean(withEngine(base, engine))),
  bad({ version: 2 }),
  bad({ version: "1" }),
  bad({ version: 1.0 }),
  bad({ clean: "false" }),
  bad({ clean: 0 }),
  bad({ mainPid: -1 }),
  bad({ mainPid: 0 }),
  bad({ mainPid: 1.5 }),
  bad({ mainPid: "4000" }),
  bad({ mainStartedAt: 0 }),
  bad({ mainStartedAt: 1.5 }),
  bad({ mainStartedAt: -1 }),
  bad({ port: 0 }),
  bad({ port: 65535 }),
  bad({ port: 65536 }),
  bad({ port: 80.5 }),
  bad({ port: "80" }),
  bad({ appVersion: 3 }),
  bad({ appVersion: "ünïcødé \u2028 \"q\" \\ \n\t\u0001" }),
  bad({ engine: { pid: 0, startedAt: 1, exe: "x" } }),
  bad({ engine: { pid: 4100, startedAt: 1_790_000_001_234, exe: "" } }),
  bad({ engine: { pid: 4100, startedAt: 1.25, exe: "e", extra: true } }),
  bad({ engine: { pid: 4100, startedAt: 0, exe: "e" } }),
  bad({ engine: { pid: 4100, exe: "e" } }),
  bad({ engine: { pid: 4100, startedAt: 5, exe: 7 } }),
  bad({ engine: "lucid-engine" }),
  bad({ engine: [] }),
  bad({ engine: 0 }),
  bad({ extra: "ignored" }),
  without("engine"),
  without("appVersion"),
  without("port"),
  without("clean"),
  "{\"version\":1.0,\"mainPid\":4.0e3,\"mainStartedAt\":1e12,\"port\":80,\"appVersion\":\"v\",\"engine\":null,\"clean\":true}",
  "{\"version\":1,\"mainPid\":4000,\"mainStartedAt\":1790000000000,\"port\":5319,\"appVersion\":\"2.3.0\",\"engine\":null,\"clean\":false,}",
  "\ufeff" + serializeLedger(base),
  "  \n" + serializeLedger(base) + "\n\n",
  "{\"version\":1,\"version\":2,\"mainPid\":4000,\"mainStartedAt\":1,\"port\":1,\"engine\":null,\"clean\":true}",
  "{\"version\":2,\"version\":1,\"mainPid\":4000,\"mainStartedAt\":1,\"port\":1,\"engine\":null,\"clean\":true}",
];

const LEDGERS: RunLedger[] = [
  base,
  withEngine(base, engine),
  markClean(withEngine(base, engine)),
  markClean(base),
  freshLedger({ mainPid: 1, mainStartedAt: 0.5, port: 1, appVersion: "" }),
  freshLedger({ mainPid: 2147483647, mainStartedAt: 1.25, port: 65535, appVersion: "ünï 日本 \"q\" \\ / \n\r\t\b\f\u0000\u001f\u007f\u2028" }),
  withEngine(base, { pid: 7, startedAt: 123.456, exe: "/usr/bin/lucid engine" }),
  withEngine(base, { pid: 7, startedAt: 1e15, exe: "\\\\srv\\x" }),
  withEngine(markClean(base), null),
  freshLedger({ mainPid: 99, mainStartedAt: 1_790_000_000_000.5, port: 8080, appVersion: "0.0.0-dev+abc" }),
];

const ASSESS: [string | null, number][] = [
  [serializeLedger(base), 5000],
  [serializeLedger(base), 4000],
  [serializeLedger(withEngine(base, engine)), 4100],
  [serializeLedger(markClean(base)), 1],
  [serializeLedger(markClean(base)), 4000],
  [null, 5000],
  ["", 5000],
  ["garbage", 5000],
  [bad({ version: 2 }), 5000],
  [bad({ clean: true }), 0],
  [without("engine"), 5000],
];

export function cases(): unknown {
  const out: Rec[] = [{ fn: "RUN_LEDGER_FILE", input: null, output: RUN_LEDGER_FILE }];
  for (const t of TEXTS) out.push({ fn: "parseLedger", input: t, output: parseLedger(t) });
  for (const l of LEDGERS) out.push({ fn: "serializeLedger", input: l, output: serializeLedger(l) });
  for (const l of LEDGERS) {
    out.push({ fn: "markClean", input: l, output: markClean(l) });
    out.push({ fn: "withEngine", input: { ledger: l, engine }, output: withEngine(l, engine) });
    out.push({ fn: "withEngine", input: { ledger: l, engine: null }, output: withEngine(l, null) });
    const o = { mainPid: l.mainPid, mainStartedAt: l.mainStartedAt, port: l.port, appVersion: l.appVersion };
    out.push({ fn: "freshLedger", input: o, output: freshLedger(o) });
  }
  for (const [t, self] of ASSESS) out.push({ fn: "assessPreviousRun", input: [t, self], output: assessPreviousRun(t, self) });
  // File helpers in a scratch folder: write each ledger, read it back. Outputs carry no paths.
  const dir = mkdtempSync(join(tmpdir(), "lucid-diff-ledger-"));
  try {
    for (const [i, l] of LEDGERS.entries()) {
      const path = join(dir, `l${i}`, RUN_LEDGER_FILE);
      mkdirSync(join(dir, `l${i}`));
      const before = readLedgerText(path);
      const wrote = writeLedger(path, l);
      out.push({ fn: "writeLedger", input: { ledger: l, parentIsFile: false }, output: { before, wrote, after: readLedgerText(path) } });
    }
    writeFileSync(join(dir, "file"), "x");
    out.push({ fn: "writeLedger", input: { ledger: base, parentIsFile: true }, output: { before: null, wrote: writeLedger(join(dir, "file", RUN_LEDGER_FILE), base), after: readLedgerText(join(dir, "file", RUN_LEDGER_FILE)) } });
  } finally { rmSync(dir, { recursive: true, force: true }); }
  return out;
}
