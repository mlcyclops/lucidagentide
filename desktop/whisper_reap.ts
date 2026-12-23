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
