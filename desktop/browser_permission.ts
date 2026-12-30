// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { isLocalFileTarget } from "./local_file_target.ts";
import { httpHost } from "./lockdown_route.ts";

export type BrowserPermission =
  | { kind: "site"; url: string; confirm: boolean }
  | { kind: "inspect" | "operation" };

const record = (value: unknown): Record<string, unknown> | null =>
  value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
const destination = (value: unknown): string | null =>
  typeof value === "string" && (httpHost(value) || isLocalFileTarget(value)) ? value.trim() : null;
const MANAGED_BROWSERS: Record<string, true> = { auto: true, own: true, chromium: true, webkit: true, relay: true, tern: true };
const CAPTURE_OPTIONS: Record<string, true> = {
  selector: true, fullPage: true, silent: true, annotate: true, format: true, quality: true, ifChanged: true, threshold: true,
};
const TAB_READS: Record<string, true> = { url: true, title: true, observe: true, ariaSnapshot: true, screenshot: true };
const OPERATION = { kind: "operation" } as const;
const INSPECT = { kind: "inspect" } as const;

/** The omp browser prelude sends one structured action per permission request. A tab name is not a destination. */
export function browserPermission(input: unknown): BrowserPermission {
  const args = record(input);
  if (!args) return OPERATION;
  if (args.action === "open") {
    const url = destination(args.url);
    if (!url) return OPERATION;
    // A page grant does not also grant starting an executable, adopting another tab, or running an init script.
    const confirm = (args.app !== undefined && (typeof args.app !== "string" || !Object.hasOwn(MANAGED_BROWSERS, args.app)))
      || args.target !== undefined || args.argv !== undefined || args.init_scripts !== undefined
      || args.downloads !== undefined || args.insecure === true;
    return { kind: "site", url, confirm };
  }
  if (args.action === "tabs") return INSPECT;
  if (args.action !== "call" || !Array.isArray(args.chain) || args.chain.length !== 1) return OPERATION;
  const step = record(args.chain[0]);
  if (!step || typeof step.method !== "string" || !Array.isArray(step.args)) return OPERATION;
  if (step.method === "goto") {
    const url = destination(step.args[0]);
    return url ? { kind: "site", url, confirm: false } : OPERATION;
  }
  if (!Object.hasOwn(TAB_READS, step.method)) return OPERATION;
  if (step.args.length === 0) return INSPECT;
  if (step.method === "screenshot" && step.args.length === 1) {
    const options = record(step.args[0]);
    if (options && Object.keys(options).every(key => Object.hasOwn(CAPTURE_OPTIONS, key))) return INSPECT;
  }
  return OPERATION;
}
