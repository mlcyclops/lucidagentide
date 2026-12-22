import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { RETRYABLE, errCode, withRetry, writeAtomic } from "../../../../../desktop/atomic_file.ts";

// A failure step is an errno name, or "none" for an error that carries no code at all.
type Step = string | null; // null = succeed
const fail = (code: string): Error => (code === "none" ? new Error("boom") : Object.assign(new Error(code), { code }));

const RETRY_SEQS: Step[][] = [
  [null],
  ["EBUSY", null],
  ["EPERM", "EACCES", "EBUSY", null],
  ["ENOENT", null],
  ["none", null],
  ["EEXIST"],
  ["EBUSY", "ENOENT", null],
  [...Array(9).fill("EBUSY"), null],
  Array(10).fill("EBUSY"),
  Array(12).fill("EACCES"),
  [...Array(9).fill("EPERM"), "ENOENT"],
];

function retryCase(seq: Step[]) {
  let calls = 0;
  try {
    const v = withRetry(() => {
      const step = seq[calls++];
      if (step) throw fail(step);
      return calls;
    });
    return { calls, ok: true, value: v, code: null };
  } catch (e) {
    return { calls, ok: false, value: null, code: errCode(e) ?? null };
  }
}

interface WriteInput {
  /** UTF-8 text, or raw bytes. */
  text?: string;
  bytes?: number[];
  /** Existing content of the target before the write, or null when absent. */
  preexisting: string | null;
  /** Failures the injected rename throws first; after the list runs out it really renames. */
  renameFails: string[];
  /** Write into a subdirectory that does not exist. */
  missingDir: boolean;
}

const WRITES: WriteInput[] = [
  { text: "hello", preexisting: null, renameFails: [], missingDir: false },
  { text: "", preexisting: null, renameFails: [], missingDir: false },
  { text: "new", preexisting: "old content that is longer", renameFails: [], missingDir: false },
  { text: "ünïcödé ✓ 日本", preexisting: null, renameFails: [], missingDir: false },
  { bytes: [0, 255, 1, 254, 10, 13], preexisting: null, renameFails: [], missingDir: false },
  { text: "x".repeat(4097), preexisting: null, renameFails: [], missingDir: false },
  { text: "retry", preexisting: "old", renameFails: ["EBUSY", "EPERM"], missingDir: false },
  { text: "fail", preexisting: "old", renameFails: ["EXDEV"], missingDir: false },
  { text: "fail", preexisting: null, renameFails: ["none"], missingDir: false },
  { text: "exhaust", preexisting: "old", renameFails: Array(10).fill("EACCES"), missingDir: false },
  { text: "nine", preexisting: null, renameFails: Array(9).fill("EBUSY"), missingDir: false },
  { text: "nodir", preexisting: null, renameFails: [], missingDir: true },
  { text: "line1\nline2\r\n", preexisting: "", renameFails: [], missingDir: false },
];

function writeCase(root: string, w: WriteInput, i: number) {
  const dir = join(root, `c${i}`);
  const target = w.missingDir ? join(dir, "missing", "target.txt") : join(dir, "target.txt");
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir);
  if (w.preexisting !== null) { writeFileSync(target, w.preexisting); chmodSync(target, 0o644); }
  let renameCalls = 0;
  const rename = (from: string, to: string) => {
    const code = w.renameFails[renameCalls++];
    if (code) throw fail(code);
    renameSync(from, to);
  };
  const data = w.bytes ? new Uint8Array(w.bytes) : w.text!;
  let ok = true, code: string | null = null, size: number | null = null;
  try { size = writeAtomic(target, data, rename).size; } catch (e) { ok = false; code = errCode(e) ?? null; }
  const content = existsSync(target) ? [...readFileSync(target)] : null;
  const mode = existsSync(target) ? (statSync(target).mode & 0o777).toString(8) : null;
  const leftovers = readdirSync(dir).filter((n) => n !== "target.txt").length;
  return { ok, code, size, renameCalls, content, mode, leftovers };
}

export function cases(): unknown {
  const out: { fn: string; input: unknown; output: unknown }[] = [];
  out.push({ fn: "RETRYABLE", input: null, output: RETRYABLE });
  for (const seq of RETRY_SEQS) out.push({ fn: "withRetry", input: seq, output: retryCase(seq) });
  const root = mkdtempSync(join(tmpdir(), "lucid-base-atomic-"));
  try {
    WRITES.forEach((w, i) => out.push({ fn: "writeAtomic", input: w, output: writeCase(root, w, i) }));
  } finally { rmSync(root, { recursive: true, force: true }); }
  return out;
}
