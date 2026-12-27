// Differential cases for desktop/crash_dumps.ts. Records: { fn, input, output }.
import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, sep } from "node:path";
import {
  CRASH_DUMP_DIR_NAME,
  CRASH_DUMP_KEEP,
  CRASH_DUMP_MAX_AGE_MS,
  MAIN_PIDS_FILE,
  crashDumpDirFor,
  isMainProcessDump,
  nextMainPids,
  planDumpPrune,
  pruneCrashDumps,
  reportedCrashDumpDir,
  werLocalDumps,
} from "../../../../../desktop/crash_dumps.ts";

type Rec = { fn: string; input: unknown; output: unknown };

const DIR_FOR: [string | null, string, string | null][] = [
  ["C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE", "win32", "C:\\Users\\a\\AppData\\Local"],
  ["C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE-7886", "win32", "C:\\Users\\a\\AppData\\Local"],
  ["C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE\\", "win32", "C:\\Users\\a\\AppData\\Local\\"],
  ["C:/Users/a/AppData/Roaming/LucidAgentIDE", "win32", "C:/Users/a/AppData/Local"],
  ["C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE", "win32", null],
  ["C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE", "win32", ""],
  ["C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE", "win32", "rel"],
  ["rel\\LucidAgentIDE", "win32", "C:\\x"],
  [null, "win32", "C:\\x"],
  ["\\\\srv\\share\\LucidAgentIDE", "win32", "\\\\srv\\local"],
  ["\\Users\\a\\Ünïcødé", "win32", "D:\\L\\..\\Local"],
  ["/home/a/.config/LucidAgentIDE", "linux", null],
  ["/Users/a/Library/Application Support/LucidAgentIDE", "darwin", "C:\\x"],
  ["/home/a/./x/../LucidAgentIDE/", "linux", null],
  ["//home//a//LucidAgentIDE", "linux", null],
  ["relative/LucidAgentIDE", "linux", null],
  ["", "linux", null],
  [null, "linux", null],
  ["/", "linux", null],
  ["C:\\Users\\a", "linux", null],
  ["/home/ü/日本", "freebsd", null],
];

const REPORTED: (string | null)[] = [
  "/u/LucidAgentIDE/crash-dumps",
  "C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\crash-dumps",
  "C:/x",
  "\\x",
  "\\\\srv\\share",
  "C:",
  "C:rel",
  "crash-dumps",
  "./crash-dumps",
  "",
  null,
  "/ünï/cødé",
];

const d = (path: string, mtimeMs: number, main?: boolean) => (main === undefined ? { path, mtimeMs } : { path, mtimeMs, main });
const PLAN: { files: { path: string; mtimeMs: number; main?: boolean }[]; opts: { keep?: number; maxAgeMs?: number; now: number } }[] = [
  { files: [], opts: { now: 0 } },
  { files: [d("/d/a.dmp", 10), d("/d/b.dmp", 30), d("/d/c.dmp", 20), d("/d/d.dmp", 40)], opts: { keep: 2, now: 2000 } },
  { files: [d("/d/a.dmp", 10), d("/d/b.dmp", 30), d("/d/c.dmp", 20), d("/d/d.dmp", 40)], opts: { keep: 0, now: 2000 } },
  { files: Array.from({ length: 9 }, (_, i) => d(`/d/x${(i * 4) % 9}.dmp`, 100 + ((i * 4) % 9))), opts: { now: 2000 } },
  { files: [d("/d/settings.dat", 1), d("/d/meta", 2), d("/d/x.dmp", 100), d("/d/y.DMP", 200), d("/d/z.Dmp", 300), d("/d/w.dmp.bak", 400)], opts: { keep: 1, now: 2000 } },
  { files: [d("/d/old.dmp", 0), d("/d/fresh.dmp", CRASH_DUMP_MAX_AGE_MS)], opts: { now: 2 * CRASH_DUMP_MAX_AGE_MS + 1 } },
  { files: [d("/d/edge.dmp", 1000), d("/d/past.dmp", 999)], opts: { maxAgeMs: 1000, now: 2000 } },
  { files: [d("/d/m1.dmp", 1, true), d("/d/m2.dmp", 2, true), d("/d/g1.dmp", 3), d("/d/g2.dmp", 4), d("/d/g3.dmp", 5)], opts: { keep: 1, now: 10 } },
  { files: [d("/d/m-stale.dmp", 1, true), d("/d/g1.dmp", 3000), d("/d/g2.dmp", 4000)], opts: { keep: 1, maxAgeMs: 2000, now: 5000 } },
  { files: [d("/d/same.dmp", 5), d("/d/same.dmp", 5), d("/d/same.dmp", 5)], opts: { keep: 1, now: 10 } },
  { files: [d("/d/tie-a.dmp", 5), d("/d/tie-b.dmp", 5), d("/d/tie-c.dmp", 5)], opts: { keep: 2, now: 10 } },
  { files: [d("/d/future.dmp", 9000), d("/d/now.dmp", 50)], opts: { keep: 1, now: 100 } },
  { files: [d("C:\\d\\ünï.dmp", 1.5), d("C:\\d\\b.dmp", 1.25)], opts: { keep: 1, now: 10 } },
  { files: [d("/d/a.dmp", 1), d("/d/b.dmp", 2)], opts: { keep: 100, now: 10 } },
];

const NEXT_PIDS: [string, number][] = [
  ["", 1],
  ["4242\n", 7],
  ["1\n2\n3", 4],
  ["  12  abc 34x 56\r\n78\t", 90],
  ["-5 +6 7.5 8", 9],
  [Array.from({ length: 60 }, (_, i) => String(i)).join("\n"), 999],
  [Array.from({ length: 49 }, (_, i) => String(i)).join(" "), 4294967295],
  ["\u00a01\u00a02\u3000", 3],
  ["٣ 3", 4],
  ["007 0", 0],
];

const WER: [string, string][] = [
  ["LucidAgentIDE.exe", "%LOCALAPPDATA%\\LucidAgentIDE"],
  ["Lucid Creator.exe", "%LOCALAPPDATA%\\LucidCreator\\"],
  ["X.EXE", "C:\\r//\\/"],
  ["x.exe", ""],
  ["ünïcødé.exe", "D:/data/"],
  ["", "C:\\r"],
  ["LucidAgentIDE", "C:\\r"],
  ["..\\Run.exe", "C:\\r"],
  ["a..b.exe", "C:\\r"],
  ["x/y.exe", "C:\\r"],
  ["x\\y.exe", "C:\\r"],
  ["C:x.exe", "C:\\r"],
  ["a\".exe", "C:\\r"],
  ["a*.exe", "C:\\r"],
  ["a|b.exe", "C:\\r"],
  [".exe", "C:\\r"],
  ["x.exe.txt", "C:\\r"],
  ["new\nline.exe", "C:\\r"],
];

function hex(b: Uint8Array): string {
  return Buffer.from(b).toString("hex");
}
const mdStr = (t: string, nul = true): Buffer => {
  const b = Buffer.alloc(4 + Buffer.byteLength(t) + (nul ? 1 : 0));
  b.writeUInt32LE(Buffer.byteLength(t), 0);
  b.write(t, 4);
  return b;
};

const MAIN_DUMP: { name: string; bytesHex: string; pids: string[] }[] = [
  { name: "LucidAgentIDE.exe.4242.dmp", bytesHex: hex(Buffer.from("MDMP")), pids: ["4242"] },
  { name: "LucidAgentIDE.exe.4242.DMP", bytesHex: hex(Buffer.from("MDMP")), pids: ["4242"] },
  { name: "LucidAgentIDE.exe.777.dmp", bytesHex: hex(Buffer.from("MDMP")), pids: ["4242"] },
  { name: "m.dmp", bytesHex: hex(Buffer.concat([Buffer.from("MDMP"), mdStr("ptype"), mdStr("browser")])), pids: [] },
  { name: "r.dmp", bytesHex: hex(Buffer.concat([Buffer.from("MDMP"), mdStr("ptype"), mdStr("renderer")])), pids: [] },
  { name: "rev.dmp", bytesHex: hex(Buffer.concat([mdStr("browser", false), mdStr("ptype", false)])), pids: [] },
  { name: "nolen.dmp", bytesHex: hex(Buffer.from("ptype browser")), pids: [] },
  { name: "empty.dmp", bytesHex: "", pids: ["1"] },
  { name: "x.4242.dmp.dmp", bytesHex: hex(Buffer.from("MDMP")), pids: ["4242"] },
  { name: "x.12a.dmp", bytesHex: hex(Buffer.from("MDMP")), pids: ["12a"] },
  { name: "x.0042.dmp", bytesHex: hex(Buffer.from("MDMP")), pids: ["42"] },
  { name: "only-ptype.dmp", bytesHex: hex(Buffer.concat([mdStr("ptype"), mdStr("gpu-process")])), pids: [] },
  { name: "ünï.5.dmp", bytesHex: hex(Buffer.from("MDMP")), pids: ["5"] },
];

// Fixed clock for the prune cases: mtimes are whole seconds before NOW.
const NOW = 1_800_000_000_000;
type PruneFile = { rel: string; ageS: number; bytesHex?: string };
const PRUNE: { files: PruneFile[]; mainPids: string | null; opts: { keep?: number; maxAgeMs?: number } }[] = [
  { files: [], mainPids: null, opts: {} },
  { files: [1, 2, 3, 4, 5, 6, 7].map((i) => ({ rel: `d${i}.dmp`, ageS: i * 10 })), mainPids: null, opts: {} },
  { files: [{ rel: "completed/r1.dmp", ageS: 500 }, { rel: "pending/r2.dmp", ageS: 400 }, { rel: "a.exe.1234.dmp", ageS: 300 }, { rel: "completed/r4.dmp", ageS: 200 }, { rel: "new/r5.dmp", ageS: 100 }, { rel: "settings.dat", ageS: 99999 }], mainPids: null, opts: { keep: 2 } },
  { files: [{ rel: "a.exe.4242.dmp", ageS: 800 }, { rel: "a.exe.777.dmp", ageS: 700 }, { rel: "pending/g0.dmp", ageS: 100 }, { rel: "pending/g1.dmp", ageS: 99 }], mainPids: "4242\n", opts: { keep: 2 } },
  { files: [{ rel: "pending/main.dmp", ageS: 900, bytesHex: hex(Buffer.concat([Buffer.from("MDMP"), mdStr("ptype"), mdStr("browser")])) }, { rel: "g0.dmp", ageS: 10 }, { rel: "g1.dmp", ageS: 9 }], mainPids: null, opts: { keep: 1 } },
  { files: [{ rel: "old.dmp", ageS: 15 * 24 * 3600 }, { rel: "fresh.dmp", ageS: 60 }], mainPids: null, opts: {} },
  { files: [{ rel: "old.dmp", ageS: 15 * 24 * 3600 }, { rel: "fresh.dmp", ageS: 60 }], mainPids: null, opts: { maxAgeMs: 30 * 24 * 3600 * 1000 } },
  { files: [{ rel: "a.exe.4242.dmp", ageS: 20 * 24 * 3600 }, { rel: "g.dmp", ageS: 1 }], mainPids: "4242", opts: { keep: 0 } },
  { files: [{ rel: "a.exe.1.dmp", ageS: 30 }, { rel: "a.exe.2.dmp", ageS: 20 }, { rel: "a.exe.3.dmp", ageS: 10 }], mainPids: "1\r\n2\r\n", opts: { keep: 1 } },
  { files: [{ rel: "X.DMP", ageS: 30 }, { rel: "y.Dmp", ageS: 20 }, { rel: "z.dmp", ageS: 10 }, { rel: "main-pids.dmp.txt", ageS: 5 }], mainPids: "", opts: { keep: 1 } },
  { files: [{ rel: "deep/a/b/c/r.dmp", ageS: 30 }, { rel: "deep/a/r.dmp", ageS: 20 }, { rel: "ünï/日本.dmp", ageS: 10 }], mainPids: null, opts: { keep: 1 } },
  { files: Array.from({ length: 25 }, (_, i) => ({ rel: `g${String(i).padStart(2, "0")}.dmp`, ageS: 100 - i })).concat([{ rel: "a.exe.9.dmp", ageS: 200 }]), mainPids: "9", opts: { keep: 3 } },
];

function withScratch<T>(f: (dir: string) => T): T {
  const dir = mkdtempSync(join(tmpdir(), "lucid-diff-crash-"));
  try { return f(dir); } finally { rmSync(dir, { recursive: true, force: true }); }
}

export function cases(): unknown {
  const out: Rec[] = [];
  out.push({
    fn: "constants",
    input: null,
    output: { CRASH_DUMP_DIR_NAME, CRASH_DUMP_KEEP, CRASH_DUMP_MAX_AGE_MS, MAIN_PIDS_FILE },
  });
  for (const [u, p, l] of DIR_FOR) out.push({ fn: "crashDumpDirFor", input: [u, p, l], output: crashDumpDirFor(u ?? undefined, p, l ?? undefined) });
  for (const e of REPORTED) out.push({ fn: "reportedCrashDumpDir", input: e, output: reportedCrashDumpDir(e ?? undefined) });
  for (const c of PLAN) out.push({ fn: "planDumpPrune", input: c, output: planDumpPrune(c.files, c.opts) });
  for (const [prev, pid] of NEXT_PIDS) out.push({ fn: "nextMainPids", input: [prev, pid], output: nextMainPids(prev, pid) });
  for (const [exe, root] of WER) {
    let output: unknown;
    try { output = werLocalDumps(exe, root); } catch (e) { output = { error: (e as Error).message }; }
    out.push({ fn: "werLocalDumps", input: [exe, root], output });
  }
  for (const c of MAIN_DUMP) {
    const output = withScratch((dir) => {
      const p = join(dir, c.name);
      writeFileSync(p, Buffer.from(c.bytesHex, "hex"));
      return isMainProcessDump(p, new Set(c.pids));
    });
    out.push({ fn: "isMainProcessDump", input: c, output });
  }
  out.push({ fn: "isMainProcessDump", input: { name: "missing.dmp", bytesHex: null, pids: [] }, output: withScratch((dir) => isMainProcessDump(join(dir, "missing.dmp"), new Set())) });
  for (const c of PRUNE) {
    const output = withScratch((dir) => {
      for (const f of c.files) {
        const p = join(dir, f.rel);
        mkdirSync(join(p, ".."), { recursive: true });
        writeFileSync(p, f.bytesHex ? Buffer.from(f.bytesHex, "hex") : Buffer.from("MDMP"));
        const t = (NOW / 1000) - f.ageS;
        utimesSync(p, t, t);
      }
      if (c.mainPids !== null) writeFileSync(join(dir, MAIN_PIDS_FILE), c.mainPids);
      const deleted = pruneCrashDumps(dir, { ...c.opts, now: NOW });
      return deleted.map((p) => relative(dir, p).split(sep).join("/")).sort();
    });
    out.push({ fn: "pruneCrashDumps", input: { ...c, now: NOW }, output });
  }
  out.push({ fn: "pruneCrashDumps", input: { missingDir: true, files: [], mainPids: null, opts: {}, now: NOW }, output: withScratch((dir) => pruneCrashDumps(join(dir, "nope"), { now: NOW })) });
  return out;
}
