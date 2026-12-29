// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/sandbox_control.ts - P-SANDBOX.12 (ADR-0390): the user's On/Off control for the Windows
// AppContainer sandbox, and the policy that bounds it.
//
// Three facts decide what the Security panel may offer:
//   - available: this is Windows and the bundled lucid-appcontainer helper is on disk;
//   - userOff:   the per-user LUCID setting (settings_store.sandboxWindowsMode === "off");
//   - policyLocked: managed policy requires runtime isolation (ADR-0068 tighten-only). A user can never
//     turn the sandbox off against it; the panel says so instead of offering the switch.
// And one host fact: registered = the one-time elevated loopback exemption exists (ADR-0174). Turning
// OFF never needs admin (it is a LUCID setting, honored at the next agent spawn). Turning ON needs the
// exemption, so when it is missing the engine registers it once behind a UAC prompt. "Remove from
// Windows" is the elevated --unregister-loopback, for users who want the host change gone entirely.
// PURE: the engine and the renderer both decide from these functions; the impure edges live in dev.ts.

import { engineFilesDir } from "./engine_discovery.ts";

export type SandboxWindowsMode = "auto" | "off";

export interface SandboxControlView {
  available: boolean;
  userOff: boolean;
  policyLocked: boolean;
  registered: boolean;
  /** P-SANDBOX.14 (ADR-0394): managed policy stops users adding folders; the panel shows a note instead. */
  foldersLocked: boolean;
  /** P-MXC.1 (ADR-0441): the Microsoft eXecution Container executor on this host. `prepNeeded` lists the
   *  elevated one-time steps the executor still recommends; `loopbackNeeded` is the moniker exemption a
   *  network-on session needs on the AppContainer tier (never on the kernel tier).
   *  P-SANDBOX.WIN1 (ADR-0658): `reason` is why the executor is not usable when `staged` is false (not
   *  staged at <dirs>, refused by the pin, no --probe answer); `bootTask` is whether the startup task that
   *  re-prepares the NUL device at every boot is registered (DACL tier only; absent elsewhere). */
  mxc?: { staged: boolean; tier?: string; prepNeeded: string[]; loopbackNeeded: boolean; source?: string; reason?: string; bootTask?: boolean };
}

/** `policyRequiresIsolation` is "policy keeps the switch on" (managedSandboxLocksOn: exec.requireIsolation
 *  OR sandbox.allowUserOff === false). The switch is offered when EITHER container runtime is on this host. */
export function sandboxControlView(i: { platform: string; helperBundled: boolean; mode?: SandboxWindowsMode; policyRequiresIsolation: boolean; registered: boolean; foldersLocked?: boolean; mxc?: SandboxControlView["mxc"] }): SandboxControlView {
  const available = i.platform === "win32" && (i.helperBundled || !!i.mxc?.staged);
  return {
    available, userOff: available && i.mode === "off" && !i.policyRequiresIsolation, policyLocked: i.policyRequiresIsolation,
    registered: available && i.registered, foldersLocked: !!i.foldersLocked,
    ...(i.mxc ? { mxc: i.mxc } : {}),
  };
}

/** PURE: which elevated steps "Prepare host" runs, from the live view. Empty means nothing to do.
 *  P-SANDBOX.WIN1: the boot task rides every prompt that prepares the NUL device (registered with -Force,
 *  so a stale copy or task is replaced). It never triggers a prompt alone: a host whose task is missing
 *  shows the NUL step pending after its next boot, and that prompt installs it. */
export function mxcHostPrepSteps(v: SandboxControlView): { systemDrive: boolean; nullDevice: boolean; loopback: boolean; bootTask: boolean } | null {
  const m = v.mxc;
  if (!m?.staged) return null;
  const nullDevice = m.prepNeeded.includes("prepare-null-device");
  const steps = { systemDrive: m.prepNeeded.includes("prepare-system-drive"), nullDevice, loopback: m.loopbackNeeded, bootTask: nullDevice };
  return steps.systemDrive || steps.nullDevice || steps.loopback ? steps : null;
}

/** Does this spawn honor the user's Off? Only when policy does not require isolation (policy wins). */
export function userTurnedSandboxOff(mode: SandboxWindowsMode | undefined, policyRequiresIsolation: boolean): boolean {
  return mode === "off" && !policyRequiresIsolation;
}

export type ModeRequest = { mode: "off" } | { mode: "auto" } | { mode: "unregister" };
export type ModeAction =
  | { action: "set-off" }
  | { action: "set-on"; registerFirst: boolean }
  | { action: "unregister" }
  | { action: "refuse"; reason: string };

/** PURE: what a panel request turns into, given the current view. Refusals carry the sentence the panel shows. */
export function planModeChange(req: ModeRequest, v: SandboxControlView): ModeAction {
  if (!v.available) return { action: "refuse", reason: "the Windows sandbox helper is not available on this host" };
  if (req.mode === "off") {
    if (v.policyLocked) return { action: "refuse", reason: "your organization's policy requires the sandbox; it cannot be turned off here" };
    return { action: "set-off" };
  }
  if (req.mode === "unregister") {
    if (v.policyLocked) return { action: "refuse", reason: "your organization's policy requires the sandbox; its Windows registration stays" };
    if (!v.userOff) return { action: "refuse", reason: "turn the sandbox off first, then remove its Windows registration" };
    return { action: "unregister" };
  }
  return { action: "set-on", registerFirst: !v.registered };
}

// ── P-SANDBOX.13 (ADR-0391): folders the user adds from the panel, and the ones LUCID always allows ─────

/** PURE: may the user grant the sandbox this picked folder? The path comes from the native Explorer
 *  dialog the ENGINE opened (never from the caller), so this only rejects picks that are too broad or
 *  pointless: a drive root, the whole user profile, the OS dirs (already readable by every AppContainer,
 *  and not a standard user's to re-ACL), and a relative / UNC path. Returns null when allowed, else the
 *  sentence the panel shows. Windows paths compared case-insensitively. ADR-0827: `dataRoot` is the engine data
 *  root (engineDataRoot), null when there is none; see dataRootRelation. */
export function refuseGrantPath(path: string, home: string, dataRoot: string | null): string | null {
  const n = path.replace(/\//g, "\\").replace(/\\+$/, "");
  const lower = n.toLowerCase();
  if (!/^[a-z]:\\/i.test(n + "\\")) return "pick a folder on a local drive (a network path cannot be granted)";
  if (/^[a-z]:$/i.test(n)) return "a whole drive is too broad - pick a folder inside it";
  // The home folder itself and every folder that contains it (C:\Users), which would grant all of it.
  const h = home.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
  if (lower === h) return "your whole user folder is too broad - pick a folder inside it";
  if (h.startsWith(lower + "\\")) return "this folder holds your whole user folder, which is too broad - pick a folder inside your user folder";
  if (/^[a-z]:\\windows(\\|$)/.test(lower) || /^[a-z]:\\program files( \(x86\))?(\\|$)/.test(lower)) return "Windows and Program Files are already readable by the sandbox and cannot be changed here";
  // ADR-R014. The folders that hold the engine folder hold the home folder, refused above.
  if (dataRootRelation(n, engineFilesDir(h))) return "this folder is LUCID's engine folder, which the sandbox is never given; pick another folder";
  const relation = dataRootRelation(n, dataRoot);
  if (relation === "holds") return "this folder holds LUCID's own data folder (saved folder grants, reports), which the sandbox is never given; pick a folder that does not contain it";
  if (relation === "inside") return "this folder is inside LUCID's own data folder (saved folder grants, reports), which the sandbox is never given; pick a folder outside it";
  return null;
}

/** ADR-0827 decision 1: the contained agent is never granted the engine data root, which holds the saved folder
 *  grants (a writable copy would let it add its own) and the incident reports. "holds": `path` is the data root
 *  or contains it; "inside": it sits inside it; null: neither, or no data root. Case-insensitive, as Windows. */
function dataRootRelation(path: string, dataRoot: string | null): "holds" | "inside" | null {
  if (!dataRoot) return null;
  const n = path.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
  const r = dataRoot.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
  if (n === r || r.startsWith(n + "\\")) return "holds";
  return n.startsWith(r + "\\") ? "inside" : null;
}

/** PURE, ADR-0827 decision 1 at a contained spawn: why the agent cannot start, or null. Refused when the workspace
 *  is, holds or sits inside the data root, or when another folder the spawn is granted is or holds it. A runtime
 *  folder inside the data root stays allowed: a held lane runs from its runtime copy in `<data root>\lane-runtime`,
 *  which does not reach the grant store. */
export function dataRootRefusal(workspace: string, grantRw: readonly string[], grantRx: readonly string[], dataRoot: string | null): string | null {
  const ws = dataRootRelation(workspace, dataRoot);
  if (ws) return `the workspace ${workspace} ${ws === "holds" ? "holds" : "is inside"} LUCID's own data folder (${dataRoot}), which the sandbox is never given. Open a different folder as the workspace.`;
  const held = [...grantRw, ...grantRx].find((p) => dataRootRelation(p, dataRoot) === "holds");
  return held ? `the sandbox would be given ${held}, which holds LUCID's own data folder (${dataRoot}). Remove it from the sandbox's folders to start.` : null;
}

/** P-SANDBOX.14 (ADR-0394): may a user-initiated folder grant (panel or agent tool) proceed? Null when
 *  allowed, else the sentence shown. Revoking is never refused: it only narrows access. */
export function refuseUserFolderAdd(v: SandboxControlView): string | null {
  if (!v.available) return "the Windows sandbox helper is not available on this host";
  if (v.foldersLocked) return "your organization manages which folders the sandbox can reach; ask your administrator to add one";
  return null;
}

/** PURE: expand a policy folder for this user. `%NAME%` reads `env` (case-insensitive, as Windows does) and
 *  a leading `~` is `home`. An unknown variable yields null: never guess at a path an admin did not mean. */
export function expandPolicyPath(raw: string, env: Record<string, string | undefined>, home: string): string | null {
  const lookup = new Map(Object.entries(env).map(([k, v]) => [k.toLowerCase(), v]));
  let missing = false;
  let out = raw.trim().replace(/%([^%]+)%/g, (_m, name: string) => {
    const v = lookup.get(name.toLowerCase());
    if (!v) { missing = true; return ""; }
    return v;
  });
  if (missing || !out) return null;
  if (out === "~" || out.startsWith("~\\") || out.startsWith("~/")) out = home + out.slice(1);
  return out.replace(/\//g, "\\").replace(/\\+$/, "");
}

export interface PolicyFolderPlan {
  grantRx: string[];
  grantRw: string[];
  /** Each skipped entry and why, for the engine log (an admin typo must be visible, never silent). */
  skipped: { entry: string; why: string }[];
}

/** PURE: turn the managed folder lists into the grants a contained spawn carries. Each entry is expanded,
 *  bounded by refuseGrantPath (policy may widen access, but never to a drive root, the whole profile or
 *  the OS dirs), and kept only when `isDir` says it exists (the helper fails the spawn on a missing path).
 *  A folder in both lists is granted read-write once. */
export function policyFolderPlan(i: { read: string[]; readWrite: string[]; env: Record<string, string | undefined>; home: string; dataRoot: string | null; isDir: (p: string) => boolean }): PolicyFolderPlan {
  const plan: PolicyFolderPlan = { grantRx: [], grantRw: [], skipped: [] };
  const seen = new Set<string>();
  const take = (entry: string, into: string[]) => {
    const path = expandPolicyPath(entry, i.env, i.home);
    if (!path) { plan.skipped.push({ entry, why: "an environment variable in it is not set" }); return; }
    const refused = refuseGrantPath(path, i.home, i.dataRoot);
    if (refused) { plan.skipped.push({ entry, why: refused }); return; }
    const key = path.toLowerCase();
    if (seen.has(key)) return;
    if (!i.isDir(path)) { plan.skipped.push({ entry, why: "no such folder on this machine" }); return; }
    seen.add(key);
    into.push(path);
  };
  for (const e of i.readWrite) take(e, plan.grantRw);
  for (const e of i.read) take(e, plan.grantRx);
  return plan;
}

export interface RuntimeFolderView {
  path: string;
  mode: "rx" | "rw";
  why: string;
}

/** PURE: the folders LUCID itself gives the contained agent so it can run (see appContainerRuntimeGrants),
 *  labeled for the panel, so the list the user sees is the COMPLETE answer to "what can it reach". */
export function runtimeFolderView(i: { workspace: string; grantRx: string[]; grantRw: string[]; tmpDir: string; policy?: PolicyFolderPlan }): RuntimeFolderView[] {
  const out: RuntimeFolderView[] = [{ path: i.workspace, mode: "rw", why: "the current workspace" }];
  // P-SANDBOX.14 (ADR-0394): the admin-approved folders come first after the workspace, labeled as policy.
  for (const p of i.policy?.grantRw ?? []) out.push({ path: p, mode: "rw", why: "allowed by your organization's policy" });
  for (const p of i.policy?.grantRx ?? []) out.push({ path: p, mode: "rx", why: "allowed by your organization's policy" });
  for (const p of i.grantRw) out.push({ path: p, mode: "rw", why: "the agent's own state (sessions, settings, audit)" });
  for (const p of i.grantRx) out.push({ path: p, mode: "rx", why: "LUCID's runtime (app files, bun, your shell, git)" });
  return out.filter((f) => f.path !== i.tmpDir);
}
