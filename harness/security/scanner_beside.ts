// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/security/scanner_beside.ts
//
// ADR-R008: the Rust scanner (native/lucid-scanner) runs BESIDE the Python one. It gets the same request
// line, its reply is compared with Python's and a difference is recorded. The answer a caller gets is
// Python's, at Python's time: nothing here is awaited by a scan, and a program that is missing, slow or
// dead only adds a record. A record holds finding types, counts and a hash, never the scanned text.

import { execFile, spawn, type ChildProcessByStdio } from "node:child_process";
import { createHash } from "node:crypto";
import { isAbsolute } from "node:path";
import type { Readable, Writable } from "node:stream";
import { promisify } from "node:util";
import type { Finding } from "../contracts.ts";
import { writeStderrNotice } from "../omp/stderr_notice.ts";
import type { ScanResponse } from "./scanner_client.ts";

/** Findings per type. */
export type FindingCounts = Partial<Record<Finding["type"], number>>;

export type BesideRecord =
  /** Once, after the program's first reply: what is being compared. */
  | { kind: "versions"; rust: string; pythonUnicode: string }
  /** The two replies to one text were not equal. `rust` is "error-reply" when it refused the request. */
  | { kind: "difference"; textSha256: string; length: number; python: FindingCounts; rust: FindingCounts | "error-reply" }
  /** The program could not answer. Recorded once; it is then left alone for a while. */
  | {
      kind: "unavailable";
      why: "not-absolute" | "spawn-failed" | "exited" | "timeout" | "malformed";
      /** The oldest text it had not answered, when there was one. */
      textSha256?: string;
      length?: number;
    };

export interface BesideOptions {
  /** The program and its arguments; the program as an absolute path. */
  command: string[];
  /** Where records go; by default one stderr line each. */
  record?: (r: BesideRecord) => void;
  /** How long a reply may take before the program counts as hung. */
  timeoutMs?: number;
}

const RETRY_MS = 30_000;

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

function same(a: Pick<ScanResponse, "findings" | "scanner_version">, b: Pick<ScanResponse, "findings" | "scanner_version">): boolean {
  return (
    a.scanner_version === b.scanner_version &&
    a.findings.length === b.findings.length &&
    a.findings.every((f, i) => {
      const g = b.findings[i];
      return g?.type === f.type && g.codepoint === f.codepoint && g.index === f.index && g.severity === f.severity && g.name === f.name;
    })
  );
}

export class ScannerBeside {
  #command: string[];
  #sink: (r: BesideRecord) => void;
  #timeoutMs: number;
  #proc: ChildProcessByStdio<Writable, Readable, null> | undefined;
  /** By request id, oldest first. */
  #waiting = new Map<string, Waiting>();
  #buf = "";
  /** After a failure, no request goes to the program before this time. */
  #retryAt = 0;
  #versionsAsked = false;

  constructor(opts: BesideOptions) {
    this.#command = opts.command;
    this.#timeoutMs = opts.timeoutMs ?? 5000;
    this.#sink = opts.record ?? ((r) => writeStderrNotice(`\n[LucidAgentIDE] scanner-beside ${JSON.stringify(r)}\n`));
  }

  /** Send the request Python was sent, and compare the two replies when both are in. Never throws.
   *  `python` is the interpreter of the Python scanner, asked once for its Unicode version. */
  observe(id: string, line: string, text: string, answer: Promise<ScanResponse>, python: string): void {
    if (Date.now() < this.#retryAt) return;
    try {
      const proc = this.#proc ?? this.#start(python);
      if (!proc) return;
      const timer = setTimeout(() => this.#fail(proc, "timeout"), this.#timeoutMs);
      this.#waiting.set(id, { text, timer, python: answer.catch(() => null) });
      proc.stdin.write(line);
    } catch {
      this.stop();
      this.#retryAt = Date.now() + RETRY_MS;
      this.#record({ kind: "unavailable", why: "spawn-failed" });
    }
  }

  /** Kill the program; replies not yet in are dropped. A later request starts it again. */
  stop(): void {
    const proc = this.#proc;
    this.#proc = undefined;
    for (const w of this.#waiting.values()) clearTimeout(w.timer);
    this.#waiting.clear();
    proc?.kill();
  }

  #record(r: BesideRecord): void {
    try {
      this.#sink(r);
    } catch { /* a record that cannot be written never reaches the scan */ }
  }

  #start(python: string): ChildProcessByStdio<Writable, Readable, null> | undefined {
    const [program, ...args] = this.#command;
    // A bare or relative name would be looked up from the working folder, which is usually the project.
    if (!program || !isAbsolute(program)) {
      this.#retryAt = Number.POSITIVE_INFINITY;
      this.#record({ kind: "unavailable", why: "not-absolute" });
      return undefined;
    }
    const proc = spawn(program, args, { stdio: ["pipe", "pipe", "ignore"] });
    this.#proc = proc;
    this.#buf = "";
    proc.on("error", () => this.#fail(proc, "spawn-failed"));
    proc.on("exit", () => this.#fail(proc, "exited"));
    // Writing to a program that has gone is reported by its exit; unheard, it would end this process.
    proc.stdin.on("error", () => {});
    proc.stdout.setEncoding("utf8");
    proc.stdout.on("data", (chunk: string) => this.#onData(proc, chunk, python));
    return proc;
  }

  #fail(proc: ChildProcessByStdio<Writable, Readable, null>, why: "spawn-failed" | "exited" | "timeout" | "malformed"): void {
    if (this.#proc !== proc) return;
    const oldest = this.#waiting.values().next().value;
    this.stop();
    this.#retryAt = Date.now() + RETRY_MS;
    this.#record({ kind: "unavailable", why, ...(oldest && { textSha256: createHash("sha256").update(oldest.text).digest("hex"), length: oldest.text.length }) });
  }

  #onData(proc: ChildProcessByStdio<Writable, Readable, null>, chunk: string, python: string): void {
    // A program already replaced may still have output in flight.
    if (this.#proc !== proc) return;
    this.#buf += chunk;
    let nl: number;
    while (this.#proc === proc && (nl = this.#buf.indexOf("\n")) >= 0) {
      const line = this.#buf.slice(0, nl);
      this.#buf = this.#buf.slice(nl + 1);
      let id: string;
      let reply: RustReply;
      try {
        const r = JSON.parse(line) as { id: unknown; error?: unknown; findings?: unknown; scanner_version?: unknown };
        if (typeof r.id !== "string") throw new Error("no id");
        id = r.id;
        if (r.error !== undefined) reply = null;
        else {
          if (!Array.isArray(r.findings) || typeof r.scanner_version !== "string") throw new Error("not a scan reply");
          if (!r.findings.every((f) => typeof f === "object" && f !== null)) throw new Error("not a finding");
          reply = { findings: r.findings as Finding[], scanner_version: r.scanner_version };
        }
      } catch {
        this.#fail(proc, "malformed");
        return;
      }
      const waiting = this.#waiting.get(id);
      if (!waiting) continue;
      this.#waiting.delete(id);
      clearTimeout(waiting.timer);
      if (reply) this.#recordVersions(python);
      void this.#compare(waiting, reply);
    }
  }

  async #compare(waiting: Waiting, rust: RustReply): Promise<void> {
    const python = await waiting.python;
    if (!python || (rust && same(python, rust))) return;
    this.#record({
      kind: "difference",
      textSha256: createHash("sha256").update(waiting.text).digest("hex"),
      length: waiting.text.length,
      python: counts(python.findings),
      rust: rust ? counts(rust.findings) : "error-reply",
    });
  }

  #recordVersions(python: string): void {
    if (this.#versionsAsked) return;
    this.#versionsAsked = true;
    // Promisified, so a program that cannot even be started is a rejection here and not a throw.
    const run = promisify(execFile);
    const ask = (program: string, args: string[]): Promise<string> =>
      run(program, args, { timeout: this.#timeoutMs }).then((r) => String(r.stdout).trim() || "unknown", () => "unknown");
    const [program = "", ...args] = this.#command;
    void Promise.all([
      ask(program, [...args, "--version"]),
      ask(python, ["-c", "import unicodedata; print(unicodedata.unidata_version)"]),
    ]).then(([rust, pythonUnicode]) => this.#record({ kind: "versions", rust, pythonUnicode }));
  }
}
