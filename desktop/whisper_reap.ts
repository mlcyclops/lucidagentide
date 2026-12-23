// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/whisper_reap.ts - P-RECOVER.5 (ADR-0848): which listener on the managed whisper port LUCID may
// stop. Only the whisper-server binary LUCID manages or resolved, compared by real image path (a name is
// not enough). Everything else stays running and the start reports the port as in use. Pure.

/** `listenerImage` and `managedImage` are real paths (symlinks resolved); null when unknown. */
export function whisperListenerAction(listenerImage: string | null, managedImage: string | null, platform: string): "stop" | "leave" {
  if (!listenerImage || !managedImage) return "leave";
  const norm = (p: string): string => (platform === "win32" ? p.replace(/\//g, "\\").toLowerCase() : p);
  return norm(listenerImage) === norm(managedImage) ? "stop" : "leave";
}

/** `lsof -a -p <pid> -d txt -Fn` output: the first text file is the process's main executable (full path,
 *  spaces kept). null when there is none. */
export function lsofTextImage(stdout: string): string | null {
  const line = stdout.split("\n").find((l) => l.startsWith("n"));
  return line ? line.slice(1).trimEnd() || null : null;
}

/** `netstat -ano -p TCP` output: pids listening on `port`. A listener is recognised by its foreign address
 *  (`0.0.0.0:0` or `[::]:0`), not by the state word, which Windows translates. */
export function netstatListeners(stdout: string, port: number): number[] {
  const pids: number[] = [];
  for (const line of stdout.split(/\r?\n/)) {
    const m = /^\s*TCP\s+\S+:(\d+)\s+(?:0\.0\.0\.0:0|\[::\]:0)\s+\S+\s+(\d+)\s*$/i.exec(line);
    if (m && Number(m[1]) === port) pids.push(Number(m[2]));
  }
  return pids;
}
