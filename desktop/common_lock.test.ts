// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side alone, between real Bun and Node processes in a temporary folder. The tests against the Rust side,
// and the 200 rounds of two starts at once, are in native/crates/lucid-base/tests/common_lock.rs.

import { afterAll, expect, test } from "bun:test";
import { type ChildProcessWithoutNullStreams, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer } from "node:net";
import { createInterface } from "node:readline";
import { APP_ENDPOINT, APP_LOCK, appLock, groupLock, tryFileLock } from "./common_lock.ts";

const CHILD = join(import.meta.dir, "scripts", "common_lock_child.ts");
const node = spawnSync("node", ["-e", "process.exit(process.features.typescript && process.getBuiltinModule('node:sqlite') ? 0 : 1)"]).status === 0;
const runtimes = node ? ["bun", "node"] : ["bun"];
console.log(`common lock on ${process.platform}: ${runtimes.join(", ")}`);
const pairs = runtimes.flatMap((a) => runtimes.map((b) => [a, b] as const));

const dirs: string[] = [], children: ChildProcessWithoutNullStreams[] = [];
const tempDir = () => { const d = mkdtempSync(join(tmpdir(), "lucid-common-lock-")); dirs.push(d); return d; };
afterAll(async () => {
  await Promise.all(children.map(end));
  for (const d of dirs) try { rmSync(d, { recursive: true, force: true }); } catch (e) { if (process.platform !== "win32") throw e; } // there a lock this process holds keeps its file
});

/** Ends our own child hard and waits until it is gone. */
const end = (c: ChildProcessWithoutNullStreams) => c.exitCode !== null || c.signalCode !== null
  ? Promise.resolve()
  : new Promise<void>((r) => { c.once("exit", () => r()); c.kill("SIGKILL"); });

async function start(runtime: string, mode: string, dir: string, waitMs: number, value: string) {
  const child = spawn(runtime, [CHILD, mode, dir, String(waitMs), value]);
  children.push(child);
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const hear = async () => (await lines.next()).value as string;
  const say = (s: string) => child.stdin.write(`${s}\n`);
  expect(await hear()).toBe("@@ready");
  say("go");
  return { child, hear, say, answer: await hear() };
}

for (const [a, b] of pairs) {
  test(`${a} holds, ${b} hands over, then takes over from the killed holder`, async () => {
    const dir = tempDir();
    const first = await start(a, "app", dir, 20_000, "first");
    expect(first.answer).toBe("@@primary");
    expect((await start(b, "app", dir, 20_000, "lucid://auth?token=é😀")).answer).toBe("@@handed-over");
    expect(await first.hear()).toBe("@@second lucid://auth?token=é😀");
    await end(first.child);
    expect(existsSync(join(dir, APP_ENDPOINT))).toBe(true);
    expect((await start(b, "app", dir, 0, "next")).answer).toBe("@@primary");
  }, 60_000);

  test(`${a} writes a group, ${b} is refused until it is released`, async () => {
    const dir = tempDir();
    const first = await start(a, "group", dir, 0, "run-state");
    expect(first.answer).toBe("@@primary");
    const second = await start(b, "group", dir, 100, "run-state");
    expect(second.answer).toBe("@@held");
    first.say("release");
    expect(await first.hear()).toBe("@@released");
    second.say("go");
    expect(await second.hear()).toBe("@@primary");
  }, 60_000);
}

test("garbage collection does not drop a lock whose result nobody kept", async () => {
  const dir = tempDir();
  await (async () => { expect(await groupLock(dir, "x", 0)).not.toBeNull(); })();
  Bun.gc(true);
  await Bun.sleep(0);
  Bun.gc(true);
  for (const r of runtimes) expect((await start(r, "group", dir, 0, "x")).answer).toBe("@@held");
}, 60_000);

test("a second try in the same process is refused and does not drop the lock", async () => {
  const dir = tempDir(), path = join(dir, "x.lock");
  const lock = (await tryFileLock(path))!;
  expect(await tryFileLock(path)).toBeNull();
  lock.release();
  lock.release(); // harmless
  const again = await tryFileLock(path);
  expect(again).not.toBeNull();
  lock.release(); // an old handle has no say over the new lock
  expect(await tryFileLock(path)).toBeNull();
  again!.release();
});

// Windows ties a lock to its handle, and root may open everything.
test.skipIf(process.platform === "win32" || process.getuid?.() === 0)("a group's file opens only for its lock", async () => {
  const dir = tempDir();
  const lock = (await groupLock(dir, "x", 0))!;
  expect(() => readFileSync(join(dir, "locks", "x.lock"))).toThrow("EACCES");
  expect(await groupLock(dir, "x", 0)).toBeNull();
  for (const r of runtimes) expect((await start(r, "group", dir, 0, "x")).answer).toBe("@@held");
  lock.release();
  expect((await start("bun", "group", dir, 0, "x")).answer).toBe("@@primary");
}, 60_000);

/** A process in which, for a time from the start of each wait (700 ms, then a minute), another try shuts the file again between our giving it its
 *  rights and the open: `openSync` of `openLockFile` is in that place. It prints what it got and after how many ms. */
const CROSSED = `
import { createRequire, syncBuiltinESMExports } from "node:module";
import { pathToFileURL } from "node:url";
// The object behind the named imports in both runtimes.
const fs = createRequire(process.env.MODULE)("node:fs");
const open = fs.openSync;
let until = 0;
fs.openSync = (path, ...how) => { if (performance.now() < until) fs.chmodSync(path, 0); return open(path, ...how); };
syncBuiltinESMExports();
// Imported only now, so that it gets the patched function.
const { groupLock } = await import(pathToFileURL(process.env.MODULE).href);
(await groupLock(process.env.DIR, "x", 0)).release(); // makes the file
for (const [wait, crossed] of [[5000, 700], [0, 60000]]) {
  const began = performance.now();
  until = began + crossed;
  const lock = await groupLock(process.env.DIR, "x", wait);
  console.log((lock ? "primary " : "held ") + Math.floor(performance.now() - began));
  lock?.release();
}
`;

test.skipIf(process.platform === "win32" || process.getuid?.() === 0)("a try that others cross is no error", () => {
  for (const r of runtimes) {
    const env = { ...process.env, MODULE: join(import.meta.dir, "common_lock.ts"), DIR: tempDir() };
    const flags = r === "node" ? ["--input-type=module"] : [];
    const { stdout, stderr } = spawnSync(r, [...flags, "-e", CROSSED], { env, encoding: "utf8", timeout: 30_000 });
    expect(stdout, `${r}: ${stderr}`).toMatch(/^primary \d+\nheld \d+\n$/);
    const [waited, atOnce] = stdout.match(/\d+/g)!.map(Number);
    expect(waited).toBeGreaterThanOrEqual(700); // it got the lock once the others stopped
    expect(atOnce).toBeGreaterThanOrEqual(250);
    expect(atOnce).toBeLessThan(10_000);
  }
}, 60_000);

// The file is root's and has mode 0400: its rights are there before and after the refusal, and nobody else changes them.
test.skipIf(process.platform !== "linux" || process.getuid?.() === 0)("a file that may not be written is told", async () => {
  const dir = tempDir();
  mkdirSync(join(dir, "locks"));
  symlinkSync("/proc/1/environ", join(dir, "locks", "x.lock"));
  for (const r of runtimes) {
    for (const wait of [0, 20_000]) {
      const began = performance.now();
      expect((await start(r, "group", dir, wait, "x")).answer).toStartWith("@@error ");
      expect(performance.now() - began).toBeLessThan(15_000);
    }
  }
}, 60_000);

test("the files are owner-only and nothing is written to the lock file", async () => {
  const dir = tempDir();
  const lock = await appLock(dir, [], () => true);
  if (process.platform !== "win32") for (const f of [APP_LOCK, APP_ENDPOINT]) expect(statSync(join(dir, f)).mode & 0o777).toBe(0o600);
  expect(statSync(join(dir, APP_LOCK)).size).toBe(0);
  if (lock.kind !== "primary") throw new Error(lock.kind);
  lock.release();
  expect(existsSync(join(dir, APP_ENDPOINT))).toBe(false);
  expect(existsSync(join(dir, APP_LOCK))).toBe(true);
});

test("bad input and an unusable lock file are errors, never a won lock", async () => {
  const dir = tempDir();
  for (const g of ["", "../x", "A", "a/b", "a\n", "a".repeat(65)]) await expect(groupLock(dir, g, 0)).rejects.toThrow("bad lock group name");
  writeFileSync(join(dir, "bad.lock"), "x".repeat(4096));
  await expect(tryFileLock(join(dir, "bad.lock"))).rejects.toThrow();
  await expect(tryFileLock(join(dir, "missing", "x.lock"))).rejects.toThrow();
});

test("long arguments stop a start only when there is somebody to hand them to", async () => {
  const dir = tempDir(), long = ["x".repeat(64 * 1024)];
  const first = await appLock(dir, long, () => true, 0);
  if (first.kind !== "primary") throw new Error(first.kind);
  await expect(appLock(dir, long, () => true, 0)).rejects.toThrow("too long");
  first.release();
});

test("a clock that is set back does not make the wait longer", async () => {
  const dir = tempDir(), now = Date.now;
  const lock = await groupLock(dir, "x", 0);
  const start = performance.now();
  try {
    const second = groupLock(dir, "x", 100);
    Date.now = () => now() - 10_000;
    expect(await second).toBeNull();
  } finally { Date.now = now; }
  expect(performance.now() - start).toBeLessThan(5_000);
  lock!.release();
});

for (const answers of [false, true]) {
  test(`the same for the app lock, with a holder that ${answers ? "greets and then says nothing" : "is not reachable"}`, async () => {
    const dir = tempDir(), now = Date.now;
    const lock = (await tryFileLock(join(dir, APP_LOCK)))!;
    let heard = "";
    const holder = createServer((s) => { s.on("data", (d) => { heard += d; }); s.on("error", () => { /* the caller left */ }); s.write("h\n"); });
    if (answers) {
      await new Promise<void>((ok) => holder.listen(0, "127.0.0.1", ok));
      const { port } = holder.address() as { port: number };
      writeFileSync(join(dir, APP_ENDPOINT), JSON.stringify({ v: 1, port, hello: "h", key: "k" }));
    }
    const start = performance.now();
    try {
      const second = appLock(dir, ["x"], () => true, 200);
      Date.now = () => now() - 10_000;
      expect((await second).kind).toBe("held");
    } finally { Date.now = now; holder.close(); }
    expect(performance.now() - start).toBeLessThan(5_000);
    expect(heard).toBe(answers ? 'k\n{"argv":["x"]}\n' : "");
    lock.release();
  }, 30_000);
}
