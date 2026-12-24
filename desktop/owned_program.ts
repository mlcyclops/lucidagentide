// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/owned_program.ts - programs that write files of a group and so must not outlive the engine that started them.
//
// While the Rust engine runs beside this one, the group can have another owner as soon as this engine has ended, however
// it ended. So a program and everything it starts end with the engine:
//
// - Linux, macOS: the program leads a process group of its own. A small shell waits on a pipe that only this engine holds
//   open; the system closes it with the engine, and the shell ends the group. The program's own arguments never go
//   through that shell.
// - Windows: a job object for each program, which the system closes with the engine, and with it everything inside.
//
// An engine that runs alone starts programs as it always did.

import { dlopen, FFIType, type Pointer, ptr } from "bun:ffi";
import { sharesGroups } from "./engine_owners.ts";
import { absoluteProgram } from "./exe_path.ts";

const running = new Set<() => void>();
let onExit = false;

/** How long a program may take to end when its time is up. */
const LAST_MS = 2_000;

/** How many of these programs run now. */
export function programsRunning(): number { return running.size; }

/** Run a program to its end and collect what it prints. No shell: `argv` is a fixed vector. After `timeoutMs` it is told to
 *  end, and what is left of it and its helpers `LAST_MS` later is ended. Without `env` it gets this engine's. */
export async function runProgram(argv: readonly string[], opts: { cwd?: string; env?: Record<string, string>; timeoutMs: number }): Promise<{ code: number; stdout: string; stderr: string }> {
  const tied = sharesGroups();
  // P-SEC.SPAWNPATH1 (ADR-0833): cwd is the project folder, so argv[0] is resolved to an absolute path first.
  const proc = Bun.spawn([absoluteProgram(argv[0]!), ...argv.slice(1)], {
    cwd: opts.cwd, ...(opts.env ? { env: opts.env } : {}), stdout: "pipe", stderr: "pipe", stdin: "ignore",
    ...(tied && process.platform !== "win32" ? { detached: true } : {}),
  });
  let end = (): void => {};
  if (tied) {
    try { end = process.platform === "win32" ? intoJob(proc.pid) : watched(proc.pid); } catch (e) { proc.kill("SIGKILL"); throw e; }
    if (!onExit) { onExit = true; process.on("exit", () => { for (const stop of running) stop(); }); }
  }
  running.add(end);
  let timer = setTimeout(() => {
    try { proc.kill(); } catch { /* already exited */ }
    timer = setTimeout(end, LAST_MS); // a helper can hold the output open
  }, opts.timeoutMs);
  try {
    const [stdout, stderr, code] = await Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text(), proc.exited]);
    return { code, stdout, stderr };
  } finally { clearTimeout(timer); running.delete(end); end(); }
}

/** Has a session of its own, so that a Ctrl+C in the terminal does not end it before the group. dash takes only this form
 *  of `kill`. */
const WATCH = 'trap "" HUP INT TERM; read -r _; kill -s KILL -- "-$1"';

/** Ends the group of `pid` when this engine ends. Returns what ends it now. */
function watched(pid: number): () => void {
  const watcher = Bun.spawn(["/bin/sh", "-c", WATCH, "sh", String(pid)], { stdin: "pipe", stdout: "ignore", stderr: "ignore", detached: true });
  watcher.unref();
  return () => {
    try { process.kill(-pid, "SIGKILL"); } catch { /* all of it has ended */ }
    watcher.kill("SIGKILL"); // the reference to it also keeps its pipe open until here
  };
}

// JOBOBJECT_EXTENDED_LIMIT_INFORMATION on 64-bit Windows: its size, and where LimitFlags lies.
const LIMITS_BYTES = 144, LIMIT_FLAGS_AT = 16, LIMITS_CLASS = 9, KILL_ON_JOB_CLOSE = 0x2000;
const PROCESS_TERMINATE = 0x1, PROCESS_SET_QUOTA = 0x100;

interface Kernel32 {
  CreateJobObjectW(attributes: null, name: null): Pointer | null;
  SetInformationJobObject(job: Pointer, kind: number, info: Pointer, bytes: number): number;
  OpenProcess(rights: number, inherit: number, pid: number): Pointer | null;
  AssignProcessToJobObject(job: Pointer, process: Pointer): number;
  CloseHandle(handle: Pointer): number;
}
let kernel32: Kernel32 | null = null;

function openKernel32(): Kernel32 {
  const { ptr: p, i32, u32 } = FFIType;
  return dlopen("kernel32.dll", {
    CreateJobObjectW: { args: [p, p], returns: p },
    SetInformationJobObject: { args: [p, i32, p, u32], returns: i32 },
    OpenProcess: { args: [u32, i32, u32], returns: p },
    AssignProcessToJobObject: { args: [p, p], returns: i32 },
    CloseHandle: { args: [p], returns: i32 },
  }).symbols as unknown as Kernel32; // bun:ffi types every symbol loosely; the table above is the contract
}

/** Puts the process into a job of its own. What it starts from then on is in it too. Returns what ends them all now. */
function intoJob(pid: number): () => void {
  const api = (kernel32 ??= openKernel32());
  const job = api.CreateJobObjectW(null, null);
  if (job === null) throw new Error("the system gave no job object for the program");
  let open = true;
  const end = (): void => { if (open) { open = false; api.CloseHandle(job); } }; // the last handle to it
  try {
    const limits = new Uint8Array(LIMITS_BYTES);
    new DataView(limits.buffer).setUint32(LIMIT_FLAGS_AT, KILL_ON_JOB_CLOSE, true);
    if (!api.SetInformationJobObject(job, LIMITS_CLASS, ptr(limits), LIMITS_BYTES)) throw new Error("the system refused the limits of the job object for the program");
    const process = api.OpenProcess(PROCESS_TERMINATE | PROCESS_SET_QUOTA, 0, pid);
    if (process === null) throw new Error("the program could not be opened for its job object");
    const taken = api.AssignProcessToJobObject(job, process);
    api.CloseHandle(process);
    if (!taken) throw new Error("the program could not be put into its job object");
  } catch (e) { end(); throw e; }
  return end;
}
