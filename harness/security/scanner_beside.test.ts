// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/security/scanner_beside.test.ts
//
// ADR-R008: the Rust scanner runs beside the Python one. Whatever it does, the answer is Python's.

import { test, expect, describe, beforeAll, afterAll, afterEach, setSystemTime, spyOn } from "bun:test";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ScannerClient, besideProgram, chooseSidecarDir } from "./scanner_client.ts";
import type { BesideOptions, BesideRecord } from "./scanner_beside.ts";
import { scanAndDecide } from "./gate.ts";

const ZWSP = String.fromCodePoint(0x200b);
const SECRET = "do-not-record-this";

// A stand-in for the Rust program; its one argument says how it misbehaves. It never finds anything
// unless told to.
const FAKE = `
const mode = process.argv[2];
if (process.argv.includes("--version")) { console.log("fake 1 unicode 0.0.0"); process.exit(0); }
const finding = { type: "private-use-area", codepoint: "U+E000", index: 0, severity: "medium", name: "<unnamed>" };
for await (const line of console) {
  const { id } = JSON.parse(line);
  if (mode === "exit") process.exit(3);
  if (mode === "hang") continue;
  if (mode === "garbage") { console.log("{not json"); continue; }
  if (mode === "error-reply") { console.log(JSON.stringify({ id, error: "scan-failed: panic" })); continue; }
  console.log(JSON.stringify({ id, findings: mode === "extra" ? [finding] : [], scanner_version: "0.2.0" }));
}
`;

let dir: string;
let fake: string;
beforeAll(() => {
  dir = mkdtempSync(join(tmpdir(), "scanbeside-"));
  fake = join(dir, "fake_scanner.ts");
  writeFileSync(fake, FAKE);
});
afterAll(() => rmSync(dir, { recursive: true, force: true, maxRetries: 20 }));
afterEach(() => setSystemTime());

interface Recorder {
  all: BesideRecord[];
  record(r: BesideRecord): void;
  of<K extends BesideRecord["kind"]>(kind: K): Extract<BesideRecord, { kind: K }>[];
  /** Wait until `count` records of `kind` are in. */
  until(kind: BesideRecord["kind"], count?: number): Promise<void>;
}

/** The records a client makes, and a wait for the next one of a kind (no sleeping). */
function recorder(): Recorder {
  const all: BesideRecord[] = [];
  const waiting: (() => void)[] = [];
  return {
    all,
    record(r: BesideRecord) {
      all.push(r);
      for (const wake of waiting.splice(0)) wake();
    },
    of<K extends BesideRecord["kind"]>(kind: K) {
      return all.filter((r): r is Extract<BesideRecord, { kind: K }> => r.kind === kind);
    },
    async until(kind: BesideRecord["kind"], count = 1) {
      while (all.filter((r) => r.kind === kind).length < count) {
        const next = Promise.withResolvers<void>();
        waiting.push(next.resolve);
        await next.promise;
      }
    },
  };
}

async function withClient(beside: BesideOptions, run: (client: ScannerClient) => Promise<void>): Promise<void> {
  const client = new ScannerClient({ timeoutMs: 4000, beside });
  client.start();
  try {
    await run(client);
  } finally {
    client.stop();
  }
}

const faked = (mode: string, rec: Recorder, timeoutMs = 4000): BesideOptions => ({
  command: [process.execPath, fake, mode],
  timeoutMs,
  record: rec.record,
});

test("a difference records types, counts and a hash, never the text; the answer is Python's", async () => {
  const rec = recorder();
  await withClient(faked("agree", rec), async (client) => {
    expect((await client.scan("benign")).findings).toEqual([]); // both find nothing: no record
    const text = `${SECRET}${ZWSP}`;
    const answer = await client.scan(text);
    expect(answer.findings.map((f) => f.type)).toEqual(["zero-width"]);
    await rec.until("difference");
    await rec.until("versions");
    expect(rec.of("difference")).toEqual([
      {
        kind: "difference",
        textSha256: new Bun.CryptoHasher("sha256").update(text).digest("hex"),
        length: text.length,
        python: { "zero-width": 1 },
        rust: {},
      },
    ]);
    expect(rec.of("versions")[0]!.rust).toBe("fake 1 unicode 0.0.0");
    expect(rec.of("versions")[0]!.pythonUnicode).toMatch(/^\d+\.\d+\.\d+$/);
    expect(rec.of("unavailable")).toEqual([]);
    expect(JSON.stringify(rec.all)).not.toContain(SECRET);
  });
});

test("a finding only the Rust side reports does not block", async () => {
  const rec = recorder();
  await withClient(faked("extra", rec), async (client) => {
    expect((await scanAndDecide(client, "benign")).block).toBe(false);
    await rec.until("difference");
    expect(rec.of("difference")[0]!.rust).toEqual({ "private-use-area": 1 });
  });
});

test("an error reply is a difference and changes nothing", async () => {
  const rec = recorder();
  await withClient(faked("error-reply", rec), async (client) => {
    expect((await scanAndDecide(client, "benign")).block).toBe(false);
    await rec.until("difference");
    expect(rec.of("difference")[0]!.rust).toBe("error-reply");
  });
});

describe("a Rust program that cannot answer changes nothing and is recorded", () => {
  for (const [mode, why] of [["exit", "exited"], ["garbage", "malformed"], ["hang", "timeout"]] as const) {
    test(`${mode}: ${why}`, async () => {
      const rec = recorder();
      await withClient(faked(mode, rec, mode === "hang" ? 1500 : 4000), async (client) => {
        expect((await scanAndDecide(client, "benign")).block).toBe(false);
        // The answer did not wait for a program that is still silent.
        if (mode === "hang") expect(rec.all).toEqual([]);
        await rec.until("unavailable");
        expect(rec.of("unavailable")[0]!.why).toBe(why);
        // Left alone for a while: the next scans answer and add no record.
        expect((await scanAndDecide(client, `edit${ZWSP}file`)).block).toBe(true);
        expect(rec.of("unavailable")).toHaveLength(1);
        // Then tried again.
        setSystemTime(new Date(Date.now() + 60_000));
        expect((await scanAndDecide(client, "benign")).block).toBe(false);
        await rec.until("unavailable", 2);
      });
    });
  }

  test("missing", async () => {
    const rec = recorder();
    await withClient({ command: [join(dir, "no-such-scanner")], record: rec.record }, async (client) => {
      expect((await scanAndDecide(client, "benign")).block).toBe(false);
      await rec.until("unavailable");
      expect(rec.of("unavailable")[0]!.why).toBe("spawn-failed");
      expect((await scanAndDecide(client, "benign")).block).toBe(false);
      expect(rec.all).toHaveLength(1);
    });
  });

  test("by default a record is one stderr line", async () => {
    const { promise: line, resolve: seen } = Promise.withResolvers<string>();
    const spy = spyOn(process.stderr, "write").mockImplementation((chunk: unknown) => {
      if (String(chunk).includes("scanner-beside")) seen(String(chunk));
      return true;
    });
    try {
      await withClient({ command: [join(dir, "no-such-scanner")] }, async (client) => {
        expect((await scanAndDecide(client, "benign")).block).toBe(false);
        expect(await line).toContain('"why":"spawn-failed"');
      });
    } finally {
      spy.mockRestore();
    }
  });
});

test("FAIL-CLOSED: a dead Python scanner blocks, whatever the Rust one would say", async () => {
  const rec = recorder();
  const client = new ScannerClient({
    beside: faked("agree", rec),
    resolveDir: () => chooseSidecarDir("/gone", "/gone-too", () => false),
  });
  client.start();
  try {
    const d = await scanAndDecide(client, "benign");
    expect(d.block).toBe(true);
    expect(d.failClosed).toBe(true);
  } finally {
    client.stop();
  }
});

// The real program, where it has been built. The wide comparison is scanner-sidecar/tests/test_rust_parity.py.
const built = existsSync(besideProgram());

describe("the setting", () => {
  const saved = process.env.LUCID_SCANNER_BESIDE;
  afterEach(() => {
    if (saved === undefined) delete process.env.LUCID_SCANNER_BESIDE;
    else process.env.LUCID_SCANNER_BESIDE = saved;
  });

  test("is off unless LUCID_SCANNER_BESIDE is 1, and a path in it names no program", () => {
    delete process.env.LUCID_SCANNER_BESIDE;
    expect(new ScannerClient().comparing).toBe(false);
    for (const value of ["", "0", join(dir, "some-program")]) {
      process.env.LUCID_SCANNER_BESIDE = value;
      expect(new ScannerClient().comparing).toBe(false);
    }
    process.env.LUCID_SCANNER_BESIDE = "1";
    expect(new ScannerClient().comparing).toBe(true);
  });

  test.skipIf(!built)("set to 1, runs the built program", async () => {
    process.env.LUCID_SCANNER_BESIDE = "1";
    const { promise: line, resolve: seen } = Promise.withResolvers<string>();
    const spy = spyOn(process.stderr, "write").mockImplementation((chunk: unknown) => {
      if (String(chunk).includes('"kind":"versions"')) seen(String(chunk));
      return true;
    });
    const client = new ScannerClient({ timeoutMs: 4000 });
    client.start();
    try {
      await client.scan("benign");
      expect(await line).toContain("lucid-scanner 0.1.0 scanner 0.2.0 unicode 15.0.0");
    } finally {
      client.stop();
      spy.mockRestore();
    }
  });
});

test.skipIf(!built)("the built Rust scanner agrees through the client", async () => {
  const rec = recorder();
  await withClient({ command: [besideProgram()], record: rec.record }, async (client) => {
    const tag = String.fromCodePoint(0xe0041);
    for (const text of ["benign", `a\u{1f389}${ZWSP}b${tag}`, "p\u0430ypal", "half \ud800 pair"]) {
      await client.scan(text);
    }
    await rec.until("versions");
    // Replies come in order, so a last, awaited answer means the four before it were compared.
    await client.scan("done");
    expect(rec.of("difference")).toEqual([]);
    expect(rec.of("unavailable")).toEqual([]);
    expect(rec.of("versions")[0]!.rust).toContain("unicode 15.0.0");
  });
});
