// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TERM.1 (ADR-0800): the engine's side of lucid-pty. Frames, the kept output and attach offsets, input, resize and
// kill against a scripted sidecar; then, when the real lucid-pty is built, a real pseudo terminal end to end.

import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { SecurityEventInput } from "./audit_export.ts";
import { encodeFrame, FRAME, FrameReader, MAX_FRAME, MAX_TERMINALS, ptyBinary, RING_BYTES, TerminalHost, UNAVAILABLE, type PtyProcess, type TerminalEvent } from "./terminal_host.ts";

interface Fake {
  proc: PtyProcess;
  argv: string[];
  env: Record<string, string>;
  writes: Uint8Array[];
  ended: boolean;
  send(kind: number, payload?: Uint8Array): void;
  finish(code: number): void;
}

function fakeSpawner(): { spawn: (argv: string[], env: Record<string, string>) => PtyProcess; made: Fake[] } {
  const made: Fake[] = [];
  return {
    made,
    spawn: (argv, env) => {
      let ctl!: ReadableStreamDefaultController<Uint8Array>;
      const { promise: exited, resolve: exit } = Promise.withResolvers<number>();
      const f: Fake = {
        argv, env, writes: [], ended: false,
        proc: {
          write: (b) => { f.writes.push(b); },
          end: () => { f.ended = true; },
          kill: () => { f.finish(1); },
          stdout: new ReadableStream<Uint8Array>({ start(c) { ctl = c; } }),
          exited,
        },
        send: (kind, payload) => ctl.enqueue(encodeFrame(kind, payload)),
        finish: (code) => { try { ctl.close(); } catch { /* closed */ } exit(code); },
      };
      made.push(f);
      return f.proc;
    },
  };
}

const enc = new TextEncoder();
const dec = new TextDecoder();
const u32 = (n: number) => { const b = new Uint8Array(4); new DataView(b.buffer).setUint32(0, n, true); return b; };
const spec = { cwd: tmpdir(), program: "/bin/sh", args: ["-l"], env: { PATH: "/usr/bin" }, cols: 100, rows: 30, label: "repo", programLabel: "sh" };
/** Wait for a condition the host's stream pump (and, below, a real subprocess) makes true. The pump reads a
 *  ReadableStream on its own schedule, so there is no promise of ours to await; this polls the condition itself,
 *  never a guessed duration. */
async function until(cond: () => boolean, ms = 2000): Promise<void> {
  const end = Date.now() + ms;
  while (!cond()) {
    if (Date.now() > end) throw new Error("timed out");
    await Bun.sleep(5);
  }
}

describe("frames", () => {
  test("decode whole and split frames; refuse a frame over the cap", () => {
    const wire = new Uint8Array([...encodeFrame(FRAME.OUTPUT, enc.encode("hello")), ...encodeFrame(FRAME.EXIT, u32(3))]);
    const r = new FrameReader();
    const got = [...wire].flatMap((b) => r.push(new Uint8Array([b])));
    expect(got.map((f) => [f.kind, f.payload.length])).toEqual([[FRAME.OUTPUT, 5], [FRAME.EXIT, 4]]);
    const big = new Uint8Array(5);
    big[0] = FRAME.OUTPUT;
    new DataView(big.buffer).setUint32(1, MAX_FRAME + 1, true);
    expect(() => new FrameReader().push(big)).toThrow();
  });
});

describe("a terminal against a scripted sidecar", () => {
  test("starts the sidecar with the folder, the size and the program after --, in the given environment", () => {
    const s = fakeSpawner();
    const host = new TerminalHost({ binary: () => "/x/lucid-pty", spawn: s.spawn });
    const r = host.open({ ...spec, cols: 5000, rows: 1 });
    expect(r.ok).toBe(true);
    expect(s.made[0]!.argv).toEqual(["/x/lucid-pty", "run", "--cwd", spec.cwd, "--cols", "1000", "--rows", "2", "--", "/bin/sh", "-l"]);
    expect(s.made[0]!.env).toEqual({ PATH: "/usr/bin" });
    host.killAll();
  });

  test("output is kept up to the cap and replayed from any offset; then live; then the exit", async () => {
    const s = fakeSpawner();
    const host = new TerminalHost({ binary: () => "/x/lucid-pty", spawn: s.spawn });
    const r = host.open(spec);
    if (!r.ok) throw new Error(r.error);
    const f = s.made[0]!;
    const chunk = 100 * 1024;
    for (let i = 0; i < 3; i++) f.send(FRAME.OUTPUT, new Uint8Array(chunk).fill(65 + i));
    await until(() => host.info(r.terminal.id)!.end === 3 * chunk);
    const replay: TerminalEvent[] = [];
    host.attach(r.terminal.id, 0, (e) => replay.push(e));
    // The oldest chunk fell out of the 256 KiB kept; the replay starts where the kept output starts.
    expect(RING_BYTES).toBeLessThan(3 * chunk);
    expect(replay[0]).toMatchObject({ t: "out", at: chunk });
    const mid: TerminalEvent[] = [];
    host.attach(r.terminal.id, 2 * chunk + 10, (e) => mid.push(e));
    expect(mid).toHaveLength(1);
    expect(mid[0]).toMatchObject({ t: "out", at: 2 * chunk + 10 });
    expect(mid[0]!.t === "out" && mid[0]!.bytes.length).toBe(chunk - 10);
    f.send(FRAME.OUTPUT, enc.encode("live"));
    f.send(FRAME.EXIT, u32(7));
    f.finish(0);
    await until(() => mid.some((e) => e.t === "exit"));
    expect(mid.map((e) => e.t)).toEqual(["out", "out", "exit"]);
    expect(mid[2]).toEqual({ t: "exit", code: 7, error: "" });
    expect(host.info(r.terminal.id)).toMatchObject({ status: "exited", code: 7 });
    // An exited terminal replays and reports its exit to a late attach too.
    const late: TerminalEvent[] = [];
    host.attach(r.terminal.id, 3 * chunk, (e) => late.push(e));
    expect(late.map((e) => e.t)).toEqual(["out", "exit"]);
    expect(late[0]!.t === "out" && dec.decode(late[0]!.bytes)).toBe("live");
  });

  test("input and resize become frames; kill sends K, closes stdin and forgets the terminal", async () => {
    const s = fakeSpawner();
    const host = new TerminalHost({ binary: () => "/x/lucid-pty", spawn: s.spawn });
    const r = host.open(spec);
    if (!r.ok) throw new Error(r.error);
    const f = s.made[0]!;
    expect(host.write(r.terminal.id, enc.encode("ls\r"))).toBe(true);
    expect(host.write(r.terminal.id, new Uint8Array(0))).toBe(false);
    expect(host.resize(r.terminal.id, 132, 9999)).toBe(true);
    expect(host.info(r.terminal.id)).toMatchObject({ cols: 132, rows: 1000 });
    const events: TerminalEvent[] = [];
    host.attach(r.terminal.id, 0, (e) => events.push(e));
    expect(host.kill(r.terminal.id)).toBe(true);
    expect(f.writes.map((w) => w[0])).toEqual([FRAME.INPUT, FRAME.RESIZE, FRAME.KILL]);
    expect(dec.decode(f.writes[0]!.subarray(5))).toBe("ls\r");
    expect([...f.writes[1]!.subarray(5)]).toEqual([132, 0, 0xe8, 0x03]);
    expect(f.ended).toBe(true);
    expect(host.info(r.terminal.id)).toBeNull();
    expect(host.write(r.terminal.id, enc.encode("x"))).toBe(false);
    f.finish(0);
    await until(() => events.some((e) => e.t === "exit"));
  });

  test("a sidecar that could not start the program reports its error", async () => {
    const s = fakeSpawner();
    const host = new TerminalHost({ binary: () => "/x/lucid-pty", spawn: s.spawn });
    const r = host.open(spec);
    if (!r.ok) throw new Error(r.error);
    s.made[0]!.send(FRAME.ERROR, enc.encode("could not start /bin/sh: not found"));
    s.made[0]!.finish(1);
    await until(() => host.info(r.terminal.id)?.status === "exited");
    expect(host.info(r.terminal.id)).toMatchObject({ code: null, error: "could not start /bin/sh: not found" });
  });

  test("refused honestly with no sidecar, and past the terminal cap", () => {
    expect(new TerminalHost({ binary: () => null, spawn: fakeSpawner().spawn }).open(spec)).toEqual({ ok: false, error: UNAVAILABLE });
    const host = new TerminalHost({ binary: () => "/x/lucid-pty", spawn: fakeSpawner().spawn });
    for (let i = 0; i < MAX_TERMINALS; i++) expect(host.open(spec).ok).toBe(true);
    expect(host.open(spec).ok).toBe(false);
    host.killAll();
    expect(host.list()).toHaveLength(0);
  });

  test("each open and each exit is one audit event, with no path, argument or environment value", async () => {
    const s = fakeSpawner();
    const events: SecurityEventInput[] = [];
    const host = new TerminalHost({ binary: () => "/x/lucid-pty", spawn: s.spawn, audit: (e) => { events.push(e); } });
    const r = host.open({ ...spec, args: ["--secret-arg"], env: { PATH: "/usr/bin", TOKENISH: "value-xyz" }, origin: "handoff", outsideGate: true, folderKind: "agent" });
    if (!r.ok) throw new Error(r.error);
    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({ category: "exec", type: "exec_decision", decision: "allow", tool: "terminal", sessionId: r.terminal.id });
    s.made[0]!.send(FRAME.EXIT, u32(2));
    s.made[0]!.finish(0);
    await until(() => host.info(r.terminal.id)!.status === "exited");
    expect(events).toHaveLength(2);
    expect(events[1]).toMatchObject({ category: "exec", type: "exec_decision", decision: "allow", tool: "terminal", sessionId: r.terminal.id });
    for (const e of events) for (const leak of [spec.cwd, "/bin/sh", "--secret-arg", "value-xyz"]) expect(e.reason).not.toContain(leak);
  });
});

describe("LUCID_PTY_BIN", () => {
  test("honored only in a source run with no managed config; a packaged or managed engine runs the shipped helper", () => {
    const dir = mkdtempSync(join(tmpdir(), "lucid-pty-bin-"));
    try {
      const mine = join(dir, "my-pty");
      writeFileSync(mine, "");
      expect(ptyBinary({ LUCID_PTY_BIN: mine }, false)).toBe(mine);
      expect(ptyBinary({ LUCID_PTY_BIN: mine }, true)).not.toBe(mine);
      expect(ptyBinary({ LUCID_PTY_BIN: mine, LUCID_RESOURCES: dir }, false)).not.toBe(mine);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

const BIN = ptyBinary();

/** Collect a real terminal's output until it exits, answering ConPTY's cursor position query like xterm.js does. */
async function runReal(host: TerminalHost, program: string, args: string[], input?: string): Promise<{ out: string; code: number | null; error: string }> {
  const r = host.open({ ...spec, program, args, env: { ...process.env } as Record<string, string>, programLabel: program });
  if (!r.ok) throw new Error(r.error);
  const seen: { out: string; exit: { code: number | null; error: string } | null; typed: boolean } = { out: "", exit: null, typed: false };
  host.attach(r.terminal.id, 0, (e) => {
    if (e.t === "exit") { seen.exit = { code: e.code, error: e.error }; return; }
    const text = dec.decode(e.bytes);
    if (text.includes("\x1b[6n")) host.write(r.terminal.id, enc.encode("\x1b[1;1R"));
    seen.out += text;
    if (input && !seen.typed) { seen.typed = true; host.write(r.terminal.id, enc.encode(input)); }
  });
  await until(() => seen.exit !== null, 20000);
  return { out: seen.out, code: seen.exit!.code, error: seen.exit!.error };
}

describe.skipIf(!BIN)("the real lucid-pty", () => {
  test("a command's output arrives through the pseudo terminal, with its exit code", async () => {
    const host = new TerminalHost();
    const win = process.platform === "win32";
    const r = await runReal(host, win ? `${process.env.SystemRoot}\\System32\\cmd.exe` : "/bin/sh", win ? ["/d", "/c", "echo lucid-term-ok"] : ["-c", "echo lucid-term-ok"]);
    expect(r.out).toContain("lucid-term-ok");
    expect(r.code).toBe(0);
  }, 30000);

  test("typed input reaches an interactive shell and exit ends it", async () => {
    const host = new TerminalHost();
    const win = process.platform === "win32";
    const r = await runReal(host, win ? `${process.env.SystemRoot}\\System32\\cmd.exe` : "/bin/sh", win ? ["/d", "/q"] : [], win ? "echo typed-%OS%-ok\rexit 4\r" : "echo typed-$((40+2))-ok\rexit 4\r");
    expect(r.out).toContain(win ? "typed-Windows_NT-ok" : "typed-42-ok");
    expect(r.code).toBe(4);
  }, 30000);
});
