// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/security/scanner_beside.test.ts
//
// ADR-R008: the Rust scanner runs beside the Python one. Whatever it does, the answer is Python's.

import { test, expect, describe, beforeAll, afterAll, afterEach, setSystemTime, spyOn } from "bun:test";
import { chmodSync, existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createHmac } from "node:crypto";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { ScannerClient, besideProgram, chooseSidecarDir } from "./scanner_client.ts";
import { ScannerBeside, newBudget, type BesideOptions, type BesideRecord } from "./scanner_beside.ts";
import { scanAndDecide } from "./gate.ts";

const ZWSP = String.fromCodePoint(0x200b);
const SECRET = "do-not-record-this";

// A stand-in for the Rust program; its one argument says how it misbehaves. It never finds anything
// unless told to.
const FAKE = `
import { writeFileSync } from "node:fs";
const mode = process.argv[2];
if (process.argv.includes("--version")) {
  console.log(mode === "bad-version" ? "${SECRET}" : "lucid-scanner 0.0.0 scanner 0.0.0 unicode 0.0.0");
  process.exit(0);
}
writeFileSync(import.meta.dir + "/started.json", JSON.stringify({ pid: process.pid, cwd: process.cwd() }));
if (mode === "stubborn") {
  process.on("SIGTERM", () => {});
  setInterval(() => {}, 1000); // nor does the end of its input end it
}
async function flood(piece) { for (;;) { process.stdout.write(piece.repeat(2000)); await Bun.sleep(0); } }
const finding = { type: "private-use-area", codepoint: "U+E000", index: 0, severity: "medium", name: "<unnamed>" };
for await (const line of console) {
  if (!line) continue; // Bun gives one at the end of the input
  const { id, text } = JSON.parse(line);
  const reply = (findings) => console.log(JSON.stringify({ id, findings, scanner_version: "0.2.0" }));
  if (mode === "exit") process.exit(3);
  if (mode === "hang") continue;
  if (mode === "flood-lines") { reply([]); await flood(JSON.stringify({ id: "x", findings: [], scanner_version: "0" }) + "\\n"); }
  if (mode === "flood-bytes") { reply([]); await flood("x".repeat(100)); }
  if (mode === "twice") { reply([]); reply([]); continue; }
  if (mode === "text-as-type") { reply([{ ...finding, type: text }]); continue; }
  if (mode === "object-as-type") { reply([{ ...finding, type: { toString: null } }]); continue; }
  if (mode === "text-as-severity") { reply([{ ...finding, severity: text }]); continue; }
  if (mode === "text-as-index") { reply([{ ...finding, index: text }]); continue; }
  if (mode === "object-as-error") { console.log(JSON.stringify({ id, error: { text } })); continue; }
  if (mode === "wrong-index") { reply([{ type: "zero-width", codepoint: "U+200B", index: 7, severity: "high", name: "ZERO WIDTH SPACE" }]); continue; }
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
  budget: newBudget(),
});

const started = (): { pid: number; cwd: string } => JSON.parse(readFileSync(join(dir, "started.json"), "utf8"));

/** Ask a beside scanner directly, with a Python reply made here. */
function ask(beside: ScannerBeside, text: string, findings: unknown = [], id = "s1", python = { program: join(dir, "no-python"), dir }): void {
  const answer = Promise.resolve({ id, findings, scanner_version: "0.2.0" } as never);
  beside.observe(id, `${JSON.stringify({ id, text, policy: {} })}\n`, text, answer, python);
}

test("a difference records types, counts and a keyed hash, never the text; the answer is Python's", async () => {
  const rec = recorder();
  const beside = faked("agree", rec);
  await withClient(beside, async (client) => {
    expect((await client.scan("benign")).findings).toEqual([]); // both find nothing: no record
    const text = `${SECRET}${ZWSP}`;
    const answer = await client.scan(text);
    expect(answer.findings.map((f) => f.type)).toEqual(["zero-width"]);
    await rec.until("difference");
    await rec.until("versions");
    expect(rec.of("difference")).toEqual([
      {
        kind: "difference",
        textHmac: createHmac("sha256", beside.budget!.key).update(text).digest("hex"),
        length: text.length,
        python: { "zero-width": 1 },
        rust: {},
        first: { field: "count", at: 0, pythonIndex: SECRET.length },
      },
    ]);
    expect(rec.of("versions")[0]!.rust).toBe("lucid-scanner 0.0.0 scanner 0.0.0 unicode 0.0.0");
    expect(rec.of("versions")[0]!.pythonUnicode).toMatch(/^\d+\.\d+\.\d+$/);
    expect(rec.of("unavailable")).toEqual([]);
    expect(JSON.stringify(rec.all)).not.toContain(SECRET);
  });
  // A plain hash would let a reader of the records check a guessed text; a key made anew cannot match it.
  expect(newBudget().key).not.toEqual(beside.budget!.key);
});

test("a difference names the first field that differs and both indexes", async () => {
  const rec = recorder();
  await withClient(faked("wrong-index", rec), async (client) => {
    await client.scan(ZWSP);
    await rec.until("difference");
    expect(rec.of("difference")[0]).toMatchObject({
      python: { "zero-width": 1 },
      rust: { "zero-width": 1 },
      first: { field: "index", at: 0, pythonIndex: 0, rustIndex: 7 },
    });
  });
});

test("one process writes a limited number of records and says how many it dropped", async () => {
  const rec = recorder();
  const beside = new ScannerBeside({ ...faked("error-reply", rec), budget: newBudget(3) });
  try {
    for (let i = 0; i < 12; i++) ask(beside, "benign", [], `s${i}`);
    await rec.until("dropped", 4);
    expect(rec.of("difference")).toHaveLength(3);
    expect(rec.of("dropped").map((r) => r.count)).toEqual([1, 2, 4, 8]);
  } finally {
    beside.stop();
  }
});

test("a Python reply that cannot be compared is recorded, and rejects nothing", async () => {
  const rec = recorder();
  const beside = new ScannerBeside(faked("extra", rec));
  try {
    ask(beside, "benign", [null, null]);
    await rec.until("not-compared");
  } finally {
    beside.stop();
  }
});

describe("nothing starts in the current folder", () => {
  const home = process.cwd();
  let project: string;
  beforeAll(() => { project = mkdtempSync(join(tmpdir(), "scanproject-")); });
  afterEach(() => process.chdir(home));
  afterAll(() => rmSync(project, { recursive: true, force: true, maxRetries: 20 }));

  test("the Rust program runs in its own folder", async () => {
    const rec = recorder();
    process.chdir(project);
    const beside = new ScannerBeside(faked("agree", rec));
    try {
      ask(beside, "benign");
      await rec.until("versions");
      expect(realpathSync(started().cwd)).toBe(realpathSync(dirname(process.execPath)));
    } finally {
      beside.stop();
    }
  });

  test("a program without an absolute path is not started", async () => {
    const rec = recorder();
    const beside = new ScannerBeside({ ...faked("agree", rec), command: ["bun", fake, "agree"] });
    ask(beside, "benign");
    expect(rec.all).toEqual([{ kind: "unavailable", why: "spawn-failed" }]);
  });

  test.skipIf(process.platform === "win32")("the version question runs isolated, in the scanner's folder", async () => {
    const seen = join(dir, "python-args");
    const program = join(dir, "python-stand-in");
    writeFileSync(program, `#!/bin/sh\n{ pwd; echo "$1"; } > "${seen}"\necho 1.2.3\n`);
    chmodSync(program, 0o755);
    const rec = recorder();
    process.chdir(project);
    const beside = new ScannerBeside(faked("agree", rec));
    try {
      ask(beside, "benign", [], "s1", { program, dir });
      await rec.until("versions");
      expect(rec.of("versions")[0]!.pythonUnicode).toBe("1.2.3");
      const [cwd, flag] = readFileSync(seen, "utf8").split("\n");
      expect(realpathSync(cwd!)).toBe(realpathSync(dir));
      expect(flag).toBe("-I");
    } finally {
      beside.stop();
    }
  });

  // With a Python that has unicodedata built in, no file could stand in for it: scanner.yml checks that its
  // Python loads the module from a file.
  test("a unicodedata.py in the current folder is not loaded", async () => {
    writeFileSync(join(project, "unicodedata.py"), `open("loaded", "w").close()\nunidata_version = "6.6.6"\n`);
    const rec = recorder();
    process.chdir(project);
    await withClient(faked("agree", rec), async (client) => {
      await client.scan("benign");
      await rec.until("versions");
      expect(rec.of("versions")[0]!.pythonUnicode).toMatch(/^1\d\.\d+\.\d+$/);
      expect(existsSync(join(project, "loaded"))).toBe(false);
    });
  });
});

test("a program that ignores SIGTERM is gone after stop()", async () => {
  const rec = recorder();
  const client = new ScannerClient({ timeoutMs: 4000, beside: faked("stubborn", rec) });
  client.start();
  await client.scan("benign");
  await rec.until("versions");
  const { pid } = started();
  process.kill(pid, 0); // running
  client.stop();
  const gone = (): boolean => {
    try {
      process.kill(pid, 0);
      return false;
    } catch {
      return true;
    }
  };
  for (const end = Date.now() + 3000; !gone() && Date.now() < end; ) await Bun.sleep(10);
  const ended = gone();
  if (!ended) process.kill(pid, "SIGKILL"); // never leave it behind
  expect(ended).toBe(true);
});

test("version words that are not versions are not recorded", async () => {
  const rec = recorder();
  await withClient(faked("bad-version", rec), async (client) => {
    await client.scan("benign");
    await rec.until("versions");
    expect(rec.of("versions")[0]!.rust).toBe("unknown");
  });
});

test("the decision is Python's when the two differ", async () => {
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
    expect(rec.of("difference")[0]!.first).toEqual({ field: "error-reply" });
  });
});

describe("a Rust program that cannot answer changes nothing and is recorded", () => {
  const modes = [
    ["exit", "exited"],
    ["garbage", "malformed"],
    ["hang", "timeout"],
    ["flood-lines", "malformed"],
    ["flood-bytes", "too-large"],
    ["twice", "malformed"],
    ["text-as-type", "malformed"],
    ["object-as-type", "malformed"],
    ["text-as-severity", "malformed"],
    ["text-as-index", "malformed"],
    ["object-as-error", "malformed"],
  ] as const;
  for (const [mode, why] of modes) {
    test(`${mode}: ${why}`, async () => {
      const rec = recorder();
      await withClient(faked(mode, rec, mode === "hang" ? 1500 : 4000), async (client) => {
        expect((await scanAndDecide(client, SECRET)).block).toBe(false);
        // The answer did not wait for a program that is still silent.
        if (mode === "hang") expect(rec.all).toEqual([]);
        await rec.until("unavailable");
        expect(rec.of("unavailable")[0]!.why).toBe(why);
        // Left alone for a while: the next scans answer and add no record.
        expect((await scanAndDecide(client, `edit${ZWSP}file`)).block).toBe(true);
        expect(rec.of("unavailable")).toHaveLength(1);
        expect(JSON.stringify(rec.all)).not.toContain(SECRET);
        // Then tried again.
        setSystemTime(new Date(Date.now() + 60_000));
        expect((await scanAndDecide(client, "benign")).block).toBe(false);
        await rec.until("unavailable", 2);
      });
    });
  }

  test("missing", async () => {
    const rec = recorder();
    await withClient({ command: [join(dir, "no-such-scanner")], record: rec.record, budget: newBudget() }, async (client) => {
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

// The tests below skip on a machine without the program; CI has to build it.
test.skipIf(built || !process.env.CI)("CI builds the Rust scanner before the tests", () => {
  throw new Error("lucid-scanner is not built: cargo build --release --locked --manifest-path native/lucid-scanner/Cargo.toml");
});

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
  await withClient({ command: [besideProgram()], record: rec.record, budget: newBudget() }, async (client) => {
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
