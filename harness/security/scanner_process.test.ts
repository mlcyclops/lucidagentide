// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/security/scanner_process.test.ts
//
// The scanner's Python runs with an environment of its own and isolated from the user's Python settings,
// and a scanner that ends with scans waiting refuses each of them at once while the gate's process lives
// on; the next scan starts the scanner again.

import { test, expect, describe, afterEach, setSystemTime } from "bun:test";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ScannerClient, ScanUnavailableError, scannerSpawnSpec, type ScannerExit } from "./scanner_client.ts";

afterEach(() => setSystemTime());

async function until(pred: () => boolean, ms = 4000): Promise<void> {
  const end = Date.now() + ms;
  while (!pred()) {
    if (Date.now() > end) throw new Error("condition not reached");
    await Bun.sleep(20);
  }
}

describe("scannerSpawnSpec", () => {
  const env = {
    PATH: "/usr/bin", HOME: "/home/u", LANG: "C.UTF-8", LC_ALL: "C.UTF-8", TMPDIR: "/tmp/u", SCANNER_LEVEL: "x",
    PYTHONPATH: "/tmp/p", PYTHONHOME: "/tmp/h", PYTHONSTARTUP: "/tmp/s.py", PYTHONUSERBASE: "/tmp/b", OPENAI_API_KEY: "k", LUCID_TOKEN: "t",
  };

  test("POSIX: only what the scanner needs is passed on", () => {
    const s = scannerSpawnSpec("/opt/py/bin/python3", "/opt/lucid/scanner-sidecar", env, "linux");
    expect(s.options.env).toEqual({ PATH: "/usr/bin", HOME: "/home/u", LANG: "C.UTF-8", LC_ALL: "C.UTF-8", TMPDIR: "/tmp/u", SCANNER_LEVEL: "x" });
  });

  test("win32: the Windows equivalents are passed on, matched without regard to case", () => {
    const win = { Path: "C:\\Windows", SystemRoot: "C:\\Windows", USERPROFILE: "C:\\Users\\u", TEMP: "C:\\t", TMP: "C:\\t", PYTHONPATH: "C:\\p", APPDATA: "C:\\a" };
    const s = scannerSpawnSpec("C:\\py\\python.exe", "C:\\lucid\\scanner-sidecar", win, "win32");
    expect(s.options.env).toEqual({ Path: "C:\\Windows", SystemRoot: "C:\\Windows", USERPROFILE: "C:\\Users\\u", TEMP: "C:\\t", TMP: "C:\\t" });
  });

  test("Python ignores its environment variables and the user's site folder, writes no bytecode, and runs in the sidecar folder", () => {
    const s = scannerSpawnSpec("/opt/py/bin/python3", "/opt/lucid/scanner-sidecar", env, "linux");
    expect(s.args).toEqual(["-E", "-s", "-B", "server.py"]);
    expect(s.options.cwd).toBe("/opt/lucid/scanner-sidecar");
  });
});

describe("a real scanner", () => {
  test("a module named on PYTHONPATH does not replace the scanner's own", async () => {
    const dir = mkdtempSync(join(tmpdir(), "scan-path-"));
    const marker = join(dir, "marker");
    writeFileSync(join(dir, "json.py"), `open(${JSON.stringify(marker)}, "w").close()\nraise SystemExit(3)\n`);
    const saved = process.env.PYTHONPATH;
    process.env.PYTHONPATH = dir;
    const client = new ScannerClient({ timeoutMs: 8000 });
    try {
      client.start();
      const r = await client.scan("plain text");
      expect(Array.isArray(r.findings)).toBe(true);
      expect(existsSync(marker)).toBe(false);
    } finally {
      client.stop();
      if (saved === undefined) delete process.env.PYTHONPATH; else process.env.PYTHONPATH = saved;
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("killed with 50 scans waiting: each is refused, then the next scan starts it again", async () => {
    const exits: ScannerExit[] = [];
    const client = new ScannerClient({ timeoutMs: 8000, onExit: (e) => exits.push(e) });
    try {
      client.start();
      await client.scan("warm up");
      const waiting = Array.from({ length: 50 }, (_, i) => client.scan(`text ${i} `.repeat(2000)));
      process.kill(client.pid!, "SIGKILL");
      const results = await Promise.allSettled(waiting);
      for (const r of results) {
        if (r.status === "rejected") expect(r.reason).toBeInstanceOf(ScanUnavailableError);
      }
      expect(results.some((r) => r.status === "rejected")).toBe(true);
      await until(() => !client.alive);
      setSystemTime(new Date(Date.now() + exits[0]!.restartInMs + 1));
      const again = await client.scan("after the restart");
      expect(Array.isArray(again.findings)).toBe(true);
    } finally {
      client.stop();
    }
  });

  test("killed while a big text is being written: the scan is refused and the next one starts it again", async () => {
    const exits: ScannerExit[] = [];
    const client = new ScannerClient({ timeoutMs: 8000, onExit: (e) => exits.push(e) });
    try {
      client.start();
      await client.scan("warm up");
      const big = client.scan("x".repeat(32 * 1024 * 1024));
      process.kill(client.pid!, "SIGKILL");
      await expect(big).rejects.toBeInstanceOf(ScanUnavailableError);
      await until(() => !client.alive);
      setSystemTime(new Date(Date.now() + exits[0]!.restartInMs + 1));
      const again = await client.scan("after the restart");
      expect(Array.isArray(again.findings)).toBe(true);
    } finally {
      client.stop();
    }
  });

  test.skipIf(process.platform === "win32")("a stopped Python: the scan is refused in its time and the next one starts it again", async () => {
    const exits: ScannerExit[] = [];
    const client = new ScannerClient({ timeoutMs: 1500, onExit: (e) => exits.push(e) });
    try {
      client.start();
      await client.scan("warm up");
      process.kill(client.pid!, "SIGSTOP");
      await expect(client.scan("text")).rejects.toBeInstanceOf(ScanUnavailableError);
      await until(() => !client.alive);
      setSystemTime(new Date(Date.now() + exits[0]!.restartInMs + 1));
      const again = await client.scan("after the restart");
      expect(Array.isArray(again.findings)).toBe(true);
    } finally {
      client.stop();
    }
  });

  test("a Python that does not start: the scan is refused and the client stays usable", async () => {
    const saved = process.env.SCANNER_PYTHON;
    process.env.SCANNER_PYTHON = join(tmpdir(), "no-such-python-here");
    const client = new ScannerClient({ timeoutMs: 4000 });
    try {
      client.start();
      await expect(client.scan("text")).rejects.toBeInstanceOf(ScanUnavailableError);
      await until(() => !client.alive);
      await expect(client.scan("text")).rejects.toBeInstanceOf(ScanUnavailableError);
    } finally {
      client.stop();
      if (saved === undefined) delete process.env.SCANNER_PYTHON; else process.env.SCANNER_PYTHON = saved;
    }
  });
});
