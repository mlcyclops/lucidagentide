// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/sandbox_panel.test.ts — P-SANDBOX.5 (ADR-0169): the "Runtime sandbox" panel builder.

import { expect, test } from "bun:test";
import { addFolderRow, controlSection, renderSandboxSection } from "./sandbox_panel.ts";
import type { SandboxStateView, SandboxStatusView } from "./bridge.ts";
import { folderGrantRefusal } from "../sandbox_status.ts";

const st = (over: Partial<SandboxStateView> = {}): SandboxStatusView => ({
  state: { backend: "seatbelt", isolated: true, disclosed: false, platform: "darwin", execBlocked: null, proxied: true, at: "t", ...over },
  egressBlocks: [],
});

test("no state yet → empty string (nothing to show before the first spawn)", () => {
  expect(renderSandboxSection(null)).toBe("");
  expect(renderSandboxSection({ state: null, egressBlocks: [] })).toBe("");
});

test("isolated backend renders the green 'isolated' posture, named, and the mediated-egress line", () => {
  const h = renderSandboxSection(st({ backend: "bwrap", proxied: true }));
  expect(h).toContain("Runtime sandbox");
  expect(h).toContain("Linux bubblewrap");
  expect(h).toContain("sbx-row good");
  expect(h).toContain("mediated");
});

test("a network-off isolated session says so (no proxy this session)", () => {
  const h = renderSandboxSection(st({ isolated: true, proxied: false }));
  expect(h).toContain("network-off");
});

test("disclosed passthrough renders the amber 'not isolated' posture with the platform and AUTO-OPENS", () => {
  const h = renderSandboxSection(st({ backend: "noop", isolated: false, disclosed: true, platform: "win32", proxied: false }));
  expect(h).toContain("not isolated");
  expect(h).toContain("win32");
  expect(h).toContain('class="acc open"'); // not-isolated auto-opens to draw the eye
});

test("fail-closed exec-blocked renders the red posture with the reason and auto-opens", () => {
  const h = renderSandboxSection(st({ backend: null, isolated: false, disclosed: false, execBlocked: "no bwrap installed", proxied: false }));
  expect(h).toContain("sbx-row bad");
  expect(h).toContain("fail-closed BLOCKED");
  expect(h).toContain("no bwrap installed");
  expect(h).toContain('class="acc open"');
});

test("ADR-0827: a start refused for a granted folder shows the folder and the way out, not a managed-policy claim", () => {
  const refused = folderGrantRefusal(["D:\\Data", "E:\\Out"], "the contained agent runtime exited 1", "win32", "t");
  const h = renderSandboxSection({ state: refused, egressBlocks: [] });
  expect(h).toContain("sbx-row bad");
  expect(h).toContain("Revoke D:\\Data, E:\\Out in Security to start.");
  expect(h).toContain("the contained agent runtime exited 1");
  expect(h).not.toContain("managed policy");
});

test("refused subprocess reach-outs are listed with a count; hostile host/reason are ESCAPED (no HTML injection)", () => {
  const status: SandboxStatusView = {
    state: st().state,
    egressBlocks: [
      { host: "<img src=x onerror=alert(1)>.cn", channel: "dns", type: "dns_query_blocked", reason: "subprocess DNS denied <b>", at: "t" },
      { host: "evil.example", channel: "connect", type: "subprocess_egress_blocked", reason: "denied", at: "t" },
    ],
  };
  const h = renderSandboxSection(status);
  expect(h).toContain("Subprocess reach-outs refused");
  expect(h).not.toContain("<img src=x"); // escaped
  expect(h).toContain("&lt;img");
  expect(h).toContain("evil.example");
  expect(h).toContain('<span class="count">2</span>'); // the block count badge
});

test("isolated + no blocks shows the reassuring 'none refused' line", () => {
  const h = renderSandboxSection(st({ isolated: true }));
  expect(h).toContain("No subprocess reach-outs have been refused");
});

// ── P-SANDBOX.8: the standing directory-grants list ──────────────────────────
test("directory grants render path, mode label, date, and a Revoke button; hostile paths are ESCAPED", () => {
  const status: SandboxStatusView = {
    ...st(),
    grants: [
      { path: "C:\\data\\<img src=x>", mode: "rw", grantedAt: "2026-02-03T10:00:00.000Z", reason: "user asked" },
      { path: "D:\\repo", mode: "rx", grantedAt: "2026-02-01T09:00:00.000Z", reason: "" },
    ],
  };
  const h = renderSandboxSection(status);
  expect(h).toContain("Directory grants");
  expect(h).toContain("read-write");
  expect(h).toContain("read-only");
  expect(h).toContain("2026-02-03");
  expect(h).not.toContain("<img src=x"); // escaped
  expect(h).toContain('data-grant-revoke="D:\\repo"');
});

test("ADR-0827: an unconfirmed row is marked, says to add the folder again, keeps Revoke and hides the agent's reason", () => {
  const h = renderSandboxSection({ ...st(), grants: [
    { path: "D:\\Planted", mode: "rw", grantedAt: "2026-12-21T00:00:00.000Z", reason: "you approved this", unconfirmed: true },
    { path: "D:\\repo", mode: "rx", grantedAt: "2026-02-01T09:00:00.000Z", reason: "added by you in the Security panel" },
  ] });
  const [planted, repo] = h.split('<div class="sbx-grant">').slice(1);
  expect(planted).toContain("not confirmed");
  expect(planted).toContain("add it again with Add folder");
  expect(planted).toContain('data-grant-revoke="D:\\Planted"');
  expect(planted).not.toContain("you approved this");
  expect(repo).not.toContain("not confirmed");
  expect(repo).toContain("added by you in the Security panel");
});

test("ADR-0827: a revoke-only row never says to add the folder again (the grant would be refused), and keeps Revoke", () => {
  const h = renderSandboxSection({ ...st(), grants: [
    { path: "C:\\Users\\dev\\AppData\\Roaming", mode: "rw", grantedAt: "2026-12-21T00:00:00.000Z", reason: "found in the old grant list", unconfirmed: true, revokeOnly: true },
  ] });
  expect(h).toContain("not confirmed");
  expect(h).toContain("LUCID no longer grants this folder");
  expect(h).not.toContain("add it again");
  expect(h).toContain('data-grant-revoke="C:\\Users\\dev\\AppData\\Roaming"');
});

test("grants stay visible/revocable even before a spawn resolves a state (grants-only accordion)", () => {
  const h = renderSandboxSection({ state: null, egressBlocks: [], grants: [{ path: "C:\\data", mode: "rx", grantedAt: "2026-02-01T00:00:00.000Z", reason: "r" }] });
  expect(h).toContain("Runtime sandbox");
  expect(h).toContain("1 directory grant");
  expect(h).toContain("data-grant-revoke");
});

test("no grants → no grants section (and the no-state guard still returns empty)", () => {
  expect(renderSandboxSection({ state: null, egressBlocks: [], grants: [] })).toBe("");
  expect(renderSandboxSection(st())).not.toContain("Directory grants");
});

// ── P-SANDBOX.12 (ADR-0390): the sandbox switch ──
const ctl = (o: Partial<{ available: boolean; userOff: boolean; policyLocked: boolean; registered: boolean }> = {}) =>
  ({ available: true, userOff: false, policyLocked: false, registered: true, ...o });

test("the switch: on offers Turn off; off offers Turn on (+ Remove from Windows while registered)", () => {
  expect(controlSection(ctl())).toContain('data-sbx-mode="off"');
  const off = controlSection(ctl({ userOff: true }));
  expect(off).toContain('data-sbx-mode="auto"');
  expect(off).toContain('data-sbx-mode="unregister"');
  expect(controlSection(ctl({ userOff: true, registered: false }))).not.toContain("unregister");
});

test("policy-locked shows a note and never a button; unavailable shows nothing", () => {
  const locked = controlSection(ctl({ policyLocked: true }));
  expect(locked).toContain("policy");
  expect(locked).not.toContain("data-sbx-mode");
  expect(controlSection(ctl({ available: false }))).toBe("");
  expect(controlSection(undefined)).toBe("");
});

test("the switch renders even before the first spawn, and Off reads as the user's choice", () => {
  expect(renderSandboxSection({ state: null, egressBlocks: [], grants: [], control: ctl() })).toContain('data-sbx-mode="off"');
  const h = renderSandboxSection({ state: { backend: "noop", isolated: false, disclosed: true, platform: "win32", execBlocked: null, proxied: false, at: "" }, egressBlocks: [], control: ctl({ userOff: true }) });
  expect(h).toContain("you turned the Windows sandbox off");
});

// ── P-SANDBOX.13 (ADR-0391): add folders, and see everything the sandbox can reach ──
test("Add folder offers read-only and read-write, and never carries a path (the engine opens the picker)", () => {
  const h = addFolderRow(ctl());
  expect(h).toContain('data-sbx-add="rx"');
  expect(h).toContain('data-sbx-add="rw"');
  expect(h).not.toContain(":\\");
  expect(addFolderRow(ctl({ available: false }))).toBe("");
});

test("the section lists user folders (with Revoke) and LUCID's always-allowed folders (without)", () => {
  const h = renderSandboxSection({
    state: { backend: "appcontainer", isolated: true, disclosed: false, platform: "win32", execBlocked: null, proxied: true, at: "" },
    egressBlocks: [],
    control: ctl(),
    grants: [{ path: "C:\\Users\\U\\Pictures\\Screenshots", mode: "rx", grantedAt: "2026-09-24T00:00:00.000Z", reason: "added by you in the Security panel" }],
    runtimeFolders: [{ path: "C:\\ws", mode: "rw", why: "the current workspace" }],
  });
  expect(h).toContain("Screenshots");
  expect(h).toContain("data-grant-revoke");
  expect(h).toContain("Always allowed");
  expect(h).toContain("the current workspace");
  expect((h.match(/data-grant-revoke/g) ?? []).length).toBe(1); // the runtime folders are not revocable
});

// ── P-SANDBOX.14 (ADR-0394): managed folders, and no em dashes anywhere in the section ──
test("policy-managed folders: a note replaces the Add folder buttons, revoking stays available", () => {
  const h = addFolderRow({ ...ctl(), foldersLocked: true });
  expect(h).toContain("Your organization manages");
  expect(h).not.toContain("data-sbx-add");
  const full = renderSandboxSection({ state: null, egressBlocks: [], control: { ...ctl(), foldersLocked: true }, grants: [{ path: "D:\\x", mode: "rx", grantedAt: "2026-09-24T00:00:00.000Z", reason: "r" }] });
  expect(full).toContain("data-grant-revoke");
});

test("the Runtime sandbox section never renders an em dash", () => {
  const states: SandboxStateView[] = [
    { backend: "appcontainer", isolated: true, disclosed: false, platform: "win32", execBlocked: null, proxied: true, at: "" },
    { backend: "appcontainer", isolated: true, disclosed: false, platform: "win32", execBlocked: null, proxied: false, at: "" },
    { backend: "noop", isolated: false, disclosed: true, platform: "win32", execBlocked: null, proxied: false, at: "" },
    { backend: null, isolated: false, disclosed: false, platform: "win32", execBlocked: "x", proxied: false, at: "" },
  ];
  const controls = [ctl(), ctl({ userOff: true }), ctl({ policyLocked: true }), { ...ctl(), foldersLocked: true }];
  for (const state of states) for (const control of controls) {
    const h = renderSandboxSection({ state, egressBlocks: [{ channel: "http", host: "h", reason: "r", at: "" } as never], control, grants: [{ path: "D:\\x", mode: "rx", grantedAt: "2026-09-24T00:00:00.000Z", reason: "r" }], runtimeFolders: [{ path: "C:\\ws", mode: "rw", why: "w" }] }, true);
    expect(h).not.toContain("\u2014");
  }
});

test("P-MXC.1 (ADR-0441): the MXC backend is named with its tier, and the pending host prep gets its one button", () => {
  const h = renderSandboxSection(st({ backend: "mxc", tier: "appcontainer-dacl", proxied: true }));
  expect(h).toContain("Microsoft eXecution Container");
  expect(h).toContain("AppContainer tier");
  const prep = renderSandboxSection({
    ...st({ backend: "noop", isolated: false, disclosed: true }),
    control: { available: true, userOff: false, policyLocked: false, registered: false, mxc: { staged: true, tier: "appcontainer-dacl", prepNeeded: ["prepare-null-device"], loopbackNeeded: true } },
  });
  expect(prep).toContain("data-mxc-prepare");
  expect(prep).toContain("NUL device");
  expect(prep).toContain("loopback exemption");
  expect(prep).not.toContain("system-drive root");
  const ready = renderSandboxSection({
    ...st({ backend: "mxc", tier: "base-container", proxied: true }),
    control: { available: true, userOff: false, policyLocked: false, registered: true, mxc: { staged: true, tier: "base-container", prepNeeded: [], loopbackNeeded: false } },
  });
  expect(ready).not.toContain("data-mxc-prepare");
  expect(ready).toContain("the host is prepared");
});

test("P-SANDBOX.WIN1 (ADR-0658): prep pending is ONE plain headline with Prepare host directly under it", () => {
  const h = renderSandboxSection({
    ...st({ backend: "noop", isolated: false, disclosed: true, platform: "win32", proxied: false, fallback: [
      { kind: "mxc-prep-pending", detail: "MXC staged but host prep pending: prepare-system-drive, prepare-null-device" },
      { kind: "helper-missing", detail: "lucid-appcontainer helper not built" },
    ] }),
    control: { available: true, userOff: false, policyLocked: false, registered: true, mxc: { staged: true, tier: "appcontainer-dacl", prepNeeded: ["prepare-system-drive", "prepare-null-device"], loopbackNeeded: false, bootTask: false } },
  });
  expect(h).toContain("Not isolated yet: this PC needs a one-time admin step");
  expect(h).toContain("host prep pending: prepare-system-drive, prepare-null-device");
  expect(h).toContain("Also: lucid-appcontainer helper not built");
  expect(h).not.toContain("is missing, needs host prep, or failed"); // no generic either/or paragraph
  expect(h).toContain("install a startup task that redoes it after every reboot");
  // the button follows the headline before anything else (the Turn off switch comes after it)
  const head = h.indexOf("one-time admin step");
  const btn = h.indexOf("data-mxc-prepare");
  expect(head).toBeGreaterThan(-1);
  expect(btn).toBeGreaterThan(head);
  expect(btn).toBeLessThan(h.indexOf('data-sbx-mode="off"'));
  expect(h.split("data-mxc-prepare").length).toBe(2); // rendered once
});

test("P-SANDBOX.WIN1: each concrete cause gets its own headline; unknown keeps the generic disclosure", () => {
  const win = (fallback?: { kind: string; detail: string }[]) => renderSandboxSection(st({ backend: "noop", isolated: false, disclosed: true, platform: "win32", proxied: false, ...(fallback ? { fallback } : {}) }));
  expect(win([{ kind: "mxc-refused", detail: "MXC executor refused: sha256 mismatch" }])).toContain("do not match the trusted version");
  expect(win([{ kind: "mxc-round-trip", detail: "MXC round trip failed: exit 5" }])).toContain("MXC round trip failed: exit 5");
  expect(win([{ kind: "mxc-not-staged", detail: "MXC not staged at C:\\a, C:\\b" }])).toContain("no container runtime is installed on this PC");
  expect(win([{ kind: "mxc-no-probe", detail: "MXC --probe did not answer" }])).toContain("did not answer");
  expect(win()).toContain("is missing, needs host prep, or failed its containment probe");
  expect(win([{ kind: "something-new", detail: "x" }])).toContain("is missing, needs host prep, or failed its containment probe");
});

test("P-SANDBOX.WIN1: a prepared AppContainer-tier host says whether the boot task is installed", () => {
  const ctl = (bootTask?: boolean) => ({ available: true, userOff: false, policyLocked: false, registered: true, mxc: { staged: true, tier: "appcontainer-dacl", prepNeeded: [], loopbackNeeded: false, ...(bootTask === undefined ? {} : { bootTask }) } });
  expect(renderSandboxSection({ ...st({ backend: "mxc", tier: "appcontainer-dacl" }), control: ctl(true) })).toContain("A startup task re-prepares the NUL device after every reboot");
  expect(renderSandboxSection({ ...st({ backend: "mxc", tier: "appcontainer-dacl" }), control: ctl(false) })).toContain("No startup task is installed yet");
  expect(renderSandboxSection({ ...st({ backend: "mxc", tier: "base-container" }), control: ctl() })).not.toContain("startup task");
});
