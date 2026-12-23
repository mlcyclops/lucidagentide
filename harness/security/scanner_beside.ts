// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/security/scanner_beside.ts
//
// ADR-R008: the Rust scanner (native/lucid-scanner) runs BESIDE the Python one. It gets the same request
// line, its reply is compared with Python's and a difference is recorded. The answer a caller gets is
// Python's, at Python's time: nothing here is awaited by a scan. What the program prints is untrusted: a
// reply is read up to a size, checked against the contract's closed lists, and matched to a request that is
// waiting for it; anything else ends the program. A record holds fixed words, numbers and a keyed hash.

import { execFile, spawn, type ChildProcessByStdio } from "node:child_process";
import { createHmac, randomBytes } from "node:crypto";
import { dirname, isAbsolute } from "node:path";
import type { Readable, Writable } from "node:stream";
import { promisify } from "node:util";
import { FINDING_TYPES, SEVERITIES, type Finding } from "../contracts.ts";
import { writeStderrNotice } from "../omp/stderr_notice.ts";
import type { ScanResponse } from "./scanner_client.ts";

/** Findings per type. */
export type FindingCounts = Partial<Record<Finding["type"], number>>;

/** Where two replies first differ. `at` is the position in the list of findings, the indexes are the two
 *  findings' places in the text; an index is absent where that side has no finding at `at`. */
export type Difference =
  | { field: "error-reply" | "scanner_version" }
  | { field: "type" | "codepoint" | "index" | "severity" | "name" | "count"; at: number; pythonIndex?: number; rustIndex?: number };

type Unavailable = "spawn-failed" | "exited" | "timeout" | "malformed" | "too-large";

export type BesideRecord =
  /** Once, after the program's first reply: what is being compared. */
  | { kind: "versions"; rust: string; pythonUnicode: string }
  /** The two replies to one text were not equal. `rust` is "error-reply" when it refused the request. */
  | { kind: "difference"; textHmac: string; length: number; python: FindingCounts; rust: FindingCounts | "error-reply"; first: Difference }
  /** The program did not answer as the contract says, and was ended. The next request after RETRY_MS starts it again. */
  | {
      kind: "unavailable";
      why: Unavailable;
      /** The oldest text it had not answered, when there was one. */
      textHmac?: string;
      length?: number;
    }
  /** Python's own reply could not be compared. */
  | { kind: "not-compared"; textHmac: string; length: number }
  /** This many records were not written since the process reached its limit. Written at 1, 2, 4, 8... */
  | { kind: "dropped"; count: number };

/** What one process may record, and the key of its hashes. */
export interface RecordBudget {
  /** Records still to be written. */
  left: number;
  dropped: number;
  /** Made for each run and never written, so a hash cannot be checked against a guessed text and equal
   *  texts match within one run only. */
  key: Uint8Array;
}

export interface BesideOptions {
  /** The program, by its absolute path, and its arguments. It runs in its own folder. */
  command: string[];
  /** Where records go; by default one stderr line each. */
  record?: (r: BesideRecord) => void;
  /** How long a reply may take before the program counts as hung. */
  timeoutMs?: number;
  /** By default the one budget of this process. */
  budget?: RecordBudget;
}

/** The interpreter of the Python scanner and the folder that scanner runs in. */
export interface PythonScanner {
  program: string;
  dir: string;
}

const RETRY_MS = 30_000;
/** Longest reply line, in UTF-16 units. A finding is about 150, so this is some 50,000 findings. */
const MAX_REPLY = 8 * 1024 * 1024;
const MAX_RECORDS = 200;

export function newBudget(left = MAX_RECORDS): RecordBudget {
  return { left, dropped: 0, key: randomBytes(32) };
}

// In a registry slot, because omp evaluates this module again for every session (ADR-0605).
const BUDGET = Symbol.for("lucid.scanner.besideBudget");
function processBudget(): RecordBudget {
  const slots = globalThis as unknown as Record<symbol, RecordBudget | undefined>;
  return (slots[BUDGET] ??= newBudget());
}

/** A reply of the program: a scan, or null when it refused the request. */
type RustReply = Pick<ScanResponse, "findings" | "scanner_version"> | null;

interface Waiting {
  text: string;
  /** Python's reply, or null when Python failed: then there is nothing to compare. */
  python: Promise<ScanResponse | null>;
  timer: ReturnType<typeof setTimeout>;
}

function counts(findings: Finding[]): FindingCounts {
  const out: FindingCounts = {};
  for (const f of findings) out[f.type] = (out[f.type] ?? 0) + 1;
  return out;
}

function firstDifference(python: Pick<ScanResponse, "findings" | "scanner_version">, rust: RustReply): Difference | null {
  if (!rust) return { field: "error-reply" };
  const [a, b] = [python.findings, rust.findings];
  for (let at = 0; at < Math.max(a.length, b.length); at++) {
    const [f, g] = [a[at], b[at]];
    const field = f && g ? (["type", "codepoint", "index", "severity", "name"] as const).find((k) => f[k] !== g[k]) : "count";
    if (field) return { field, at, ...(f && { pythonIndex: f.index }), ...(g && { rustIndex: g.index }) };
  }
  return python.scanner_version === rust.scanner_version ? null : { field: "scanner_version" };
}

function isFinding(f: unknown): f is Finding {
  if (typeof f !== "object" || f === null) return false;
  const { type, codepoint, index, severity, name } = f as Record<string, unknown>;
  return (
    (FINDING_TYPES as readonly unknown[]).includes(type) &&
    (SEVERITIES as readonly unknown[]).includes(severity) &&
    typeof codepoint === "string" &&
    Number.isSafeInteger(index) &&
    (index as number) >= 0 &&
    typeof name === "string"
  );
}

/** Read one line of the program. Throws when it is not a reply of the contract. */
function parseReply(line: string): { id: string; reply: RustReply } {
  const r = JSON.parse(line) as { id?: unknown; error?: unknown; findings?: unknown; scanner_version?: unknown } | null;
  if (typeof r?.id !== "string") throw new Error("no id");
  if (typeof r.error === "string") return { id: r.id, reply: null };
  if (r.error !== undefined || !Array.isArray(r.findings) || !r.findings.every(isFinding) || typeof r.scanner_version !== "string") {
    throw new Error("not a scan reply");
  }
  return { id: r.id, reply: { findings: r.findings, scanner_version: r.scanner_version } };
}

type Program = ChildProcessByStdio<Writable, Readable, null>;

export class ScannerBeside {
  #command: string[];
  #sink: (r: BesideRecord) => void;
  #timeoutMs: number;
  #budget: RecordBudget;
  #proc: Program | undefined;
  /** By request id, oldest first. */
  #waiting = new Map<string, Waiting>();
  /** The unfinished line, as it came in, and its length. */
  #partial: string[] = [];
  #partialLength = 0;
  /** After a failure, no request goes to the program before this time. */
  #retryAt = 0;
  #versionsAsked = false;

  constructor(opts: BesideOptions) {
    this.#command = opts.command;
    this.#timeoutMs = opts.timeoutMs ?? 5000;
    this.#sink = opts.record ?? ((r) => writeStderrNotice(`\n[LucidAgentIDE] scanner-beside ${JSON.stringify(r)}\n`));
    this.#budget = opts.budget ?? processBudget();
  }

  /** Send the request Python was sent, and compare the two replies when both are in. Never throws.
   *  `python` is asked once for its Unicode version. */
  observe(id: string, line: string, text: string, answer: Promise<ScanResponse>, python: PythonScanner): void {
    if (Date.now() < this.#retryAt) return;
    try {
      const proc = this.#proc ?? this.#start(python);
      const timer = setTimeout(() => this.#fail(proc, "timeout"), this.#timeoutMs);
      this.#waiting.set(id, { text, timer, python: answer.catch(() => null) });
      proc.stdin.write(line);
    } catch {
      this.stop();
      this.#retryAt = Date.now() + RETRY_MS;
      this.#record({ kind: "unavailable", why: "spawn-failed" });
    }
  }

  /** End the program; replies not yet in are dropped. A later request starts it again. */
  stop(): void {
    const proc = this.#proc;
    this.#proc = undefined;
    for (const w of this.#waiting.values()) clearTimeout(w.timer);
    this.#waiting.clear();
    this.#partial = [];
    this.#partialLength = 0;
    if (!proc) return;
    // It holds no state, so it is not asked to end. Neither it nor its pipes may keep this process alive.
    proc.kill("SIGKILL");
    proc.stdin.destroy();
    proc.stdout.destroy();
    proc.unref();
  }

  #record(r: BesideRecord): void {
    const budget = this.#budget;
    if (budget.left > 0) budget.left--;
    else {
      budget.dropped++;
      if ((budget.dropped & (budget.dropped - 1)) !== 0) return;
      r = { kind: "dropped", count: budget.dropped };
    }
    try {
      this.#sink(r);
    } catch { /* a record that cannot be written never reaches the scan */ }
  }

  #textKey(text: string): { textHmac: string; length: number } {
    return { textHmac: createHmac("sha256", this.#budget.key).update(text).digest("hex"), length: text.length };
  }

  #start(python: PythonScanner): Program {
    const [program = "", ...args] = this.#command;
    // This process may run in the user's project: nothing is started from there, nor looked up on PATH.
    if (!isAbsolute(program)) throw new Error("the program has no absolute path");
    const proc = spawn(program, args, { cwd: dirname(program), stdio: ["pipe", "pipe", "ignore"] });
    this.#proc = proc;
    proc.on("error", () => this.#fail(proc, "spawn-failed"));
    proc.on("exit", () => this.#fail(proc, "exited"));
    // Writing to a program that has gone is reported by its exit; unheard, it would end this process.
    proc.stdin.on("error", () => {});
    proc.stdout.on("error", () => {});
    proc.stdout.setEncoding("utf8");
    proc.stdout.on("data", (chunk: string) => this.#onData(proc, chunk, python));
    return proc;
  }

  #fail(proc: Program, why: Unavailable): void {
    if (this.#proc !== proc) return;
    const oldest = this.#waiting.values().next().value;
    this.stop();
    this.#retryAt = Date.now() + RETRY_MS;
    this.#record({ kind: "unavailable", why, ...(oldest && this.#textKey(oldest.text)) });
  }

  #onData(proc: Program, chunk: string, python: PythonScanner): void {
    let from = 0;
    // A program already replaced or ended may still have output in flight.
    while (this.#proc === proc) {
      const nl = chunk.indexOf("\n", from);
      const piece = chunk.slice(from, nl < 0 ? undefined : nl);
      this.#partialLength += piece.length;
      if (this.#partialLength > MAX_REPLY) return this.#fail(proc, "too-large");
      this.#partial.push(piece);
      if (nl < 0) return;
      const line = this.#partial.join("");
      this.#partial = [];
      this.#partialLength = 0;
      from = nl + 1;
      this.#onReply(proc, line, python);
    }
  }

  #onReply(proc: Program, line: string, python: PythonScanner): void {
    let id: string;
    let reply: RustReply;
    try {
      ({ id, reply } = parseReply(line));
    } catch {
      return this.#fail(proc, "malformed");
    }
    const waiting = this.#waiting.get(id);
    // Each request has one reply: an id nobody waits for is as wrong as a line that is not JSON.
    if (!waiting) return this.#fail(proc, "malformed");
    this.#waiting.delete(id);
    clearTimeout(waiting.timer);
    if (reply) this.#recordVersions(python);
    void this.#compare(waiting, reply);
  }

  /** Never rejects: nobody waits for it. */
  async #compare(waiting: Waiting, rust: RustReply): Promise<void> {
    const python = await waiting.python;
    if (!python) return;
    let record: BesideRecord;
    try {
      const first = firstDifference(python, rust);
      if (!first) return;
      record = {
        kind: "difference",
        ...this.#textKey(waiting.text),
        python: counts(python.findings),
        rust: rust ? counts(rust.findings) : "error-reply",
        first,
      };
    } catch {
      record = { kind: "not-compared", ...this.#textKey(waiting.text) };
    }
    this.#record(record);
  }

  #recordVersions(python: PythonScanner): void {
    if (this.#versionsAsked) return;
    this.#versionsAsked = true;
    // Promisified, so a program that cannot even be started is a rejection here and not a throw.
    const run = promisify(execFile);
    const ask = (program: string, args: string[], cwd: string, shape: RegExp): Promise<string> =>
      run(program, args, { cwd, timeout: this.#timeoutMs, killSignal: "SIGKILL", maxBuffer: 1024 }).then(
        (r) => shape.exec(String(r.stdout).trim())?.[0] ?? "unknown",
        () => "unknown",
      );
    const [program = "", ...args] = this.#command;
    void Promise.all([
      ask(program, [...args, "--version"], dirname(program), /^lucid-scanner [\d.]{1,20} scanner [\d.]{1,20} unicode [\d.]{1,20}$/),
      // -I: modules come from the interpreter's own folders, not from the current one or the environment.
      ask(python.program, ["-I", "-B", "-c", "import unicodedata; print(unicodedata.unidata_version)"], python.dir, /^\d{1,3}\.\d{1,3}\.\d{1,3}$/),
    ]).then(([rust, pythonUnicode]) => this.#record({ kind: "versions", rust, pythonUnicode }));
  }
}
