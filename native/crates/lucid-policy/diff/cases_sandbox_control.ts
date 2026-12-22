// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import * as m from "../../../../desktop/sandbox_control.ts";

type Case = { input: unknown; output: unknown };
// JSON-safe: undefined -> null, keys kept in TS order.
const j = (v: unknown): unknown => JSON.parse(JSON.stringify(v ?? null, (_k, x) => (x === undefined ? null : x)));

type VI = Parameters<typeof m.sandboxControlView>[0];
const base: VI = { platform: "win32", helperBundled: true, mode: "auto", policyRequiresIsolation: false, registered: true };
const mxcA = { staged: true, tier: "dacl", prepNeeded: ["prepare-null-device", "prepare-system-drive"], loopbackNeeded: false, bootTask: false };
const mxcB = { staged: true, prepNeeded: [], loopbackNeeded: true };
const mxcC = { staged: false, prepNeeded: ["prepare-null-device"], loopbackNeeded: true, reason: "not staged" };
const mxcD = { staged: true, prepNeeded: [], loopbackNeeded: false };
const mxcE = { staged: true, prepNeeded: ["prepare-system-drive"], loopbackNeeded: false };
const viewInputs: VI[] = [
  base, { ...base, mode: "off" }, { ...base, mode: undefined }, { ...base, mode: "off", policyRequiresIsolation: true },
  { ...base, helperBundled: false }, { ...base, helperBundled: false, mxc: mxcA }, { ...base, platform: "linux", mode: "off" },
  { ...base, registered: false, foldersLocked: true }, { ...base, platform: "Win32" }, { ...base, helperBundled: false, mxc: mxcC },
  { ...base, mxc: mxcB }, { ...base, mxc: mxcD }, { ...base, mxc: mxcE },
];
const views = viewInputs.map((i) => m.sandboxControlView(i));

const HOME = "C:\\Users\\User";
const DATA = "C:\\Users\\User\\AppData\\Roaming\\LUCID";
const grantPaths = ["", "C:\\", "c:", "c:/", "C:\\Users\\User\\Pictures", "c:\\users\\user\\", "C:\\Users", "C:\\Users\\UserData",
  "C:\\Windows", "c:\\windowsapps", "C:\\Program Files (x86)\\T", "C:\\Program Files\\", "\\\\server\\share", "relative\\dir",
  "c:/users/user/appdata/roaming/lucid/", "C:\\Users\\User\\AppData", "C:\\Users\\User\\AppData\\Roaming\\LUCID\\x",
  "C:\\Users\\User\\AppData\\Roaming\\LUCID-other", "D:\\данные\\ü", "C:\\\\\\",
  "C:\\Windows\\System32", "c:\\windows\n", "C:\\Windows\\", "c:\\windows\\system32\\drivers", "/", "\\"];

const envA: Record<string, string | undefined> = { USERPROFILE: "C:\\Users\\U", Share: "D:\\s", EMPTY: "", UNDEF: undefined, share: "E:\\later" };
const expandRaw = ["%userprofile%\\Docs\\", "%SHARE%/ref", "~", "~\\Pictures", "~/a/b/", "~x", "%NOPE%\\x", "  ", "", "%EMPTY%\\x",
  "%UNDEF%", "100%", "%%", "%USERPROFILE%%Share%", "  D:/ü/日本/  ", "/", "\\", "\\\\", "//", "%EMPTY%\\", "%EMPTY%/", "~/", "~\\"];

export default function cases(): Record<string, Case[]> {
  const reqs: m.ModeRequest[] = [{ mode: "off" }, { mode: "auto" }, { mode: "unregister" }];
  const exists = new Set(["c:\\users\\u\\documents\\specs", "d:\\scratch", "d:\\both", "d:\\ü"]);
  const planInputs = [
    { read: [], readWrite: [], env: {}, home: "C:\\Users\\U", dataRoot: null, existing: [] as string[] },
    { read: ["%USERPROFILE%\\Documents\\Specs", "D:\\both", "C:\\", "%USERPROFILE%", "C:\\Windows", "D:\\gone", "%UNSET%\\x"], readWrite: ["D:\\scratch", "d:\\both\\"], env: { USERPROFILE: "C:\\Users\\U" }, home: "C:\\Users\\U", dataRoot: null, existing: [...exists] },
    { read: ["D:\\scratch", "d:\\SCRATCH"], readWrite: [], env: {}, home: "C:\\Users\\U", dataRoot: null, existing: [...exists] },
    { read: ["D:\\ü", "~\\x"], readWrite: ["\\\\srv\\x"], env: {}, home: "C:\\Users\\U", dataRoot: "D:\\ü", existing: [...exists] },
    { read: ["D:\\gone", "D:\\gone"], readWrite: ["D:\\gone"], env: {}, home: "C:\\Users\\U", dataRoot: null, existing: [] },
    { read: ["D:/both/"], readWrite: [], env: {}, home: "C:\\Users\\U", dataRoot: "D:\\", existing: [...exists] },
    { read: ["  "], readWrite: [""], env: {}, home: "C:\\Users\\U", dataRoot: null, existing: [...exists] },
    { read: ["%a%"], readWrite: ["%A%\\x"], env: { a: "D:\\scratch" }, home: "C:\\Users\\U", dataRoot: null, existing: [...exists] },
    { read: ["C:\\Users"], readWrite: ["c:\\users\\u"], env: {}, home: "C:\\Users\\U", dataRoot: null, existing: ["c:\\users", "c:\\users\\u"] },
    { read: ["D:\\both"], readWrite: ["D:\\both"], env: {}, home: "C:\\Users\\U", dataRoot: "D:\\both\\inner", existing: [...exists] },
    { read: ["/"], readWrite: ["\\"], env: {}, home: "C:\\Users\\U", dataRoot: null, existing: [...exists] },
    { read: ["%EMPTY%\\"], readWrite: ["//"], env: { EMPTY: "" }, home: "C:\\Users\\U", dataRoot: null, existing: [...exists] },
  ];
  const rtInputs = [
    { workspace: "C:\\ws", grantRx: [], grantRw: [], tmpDir: "C:\\t" },
    { workspace: "C:\\t", grantRx: [], grantRw: [], tmpDir: "C:\\t" },
    { workspace: "C:\\ws", grantRx: ["C:\\app", "C:\\t"], grantRw: ["C:\\.omp"], tmpDir: "C:\\t" },
    { workspace: "", grantRx: [""], grantRw: [], tmpDir: "" },
    { workspace: "C:\\ws", grantRx: [], grantRw: [], tmpDir: "c:\\WS" },
    { workspace: "C:\\ws", grantRx: ["C:\\a"], grantRw: ["C:\\a"], tmpDir: "x", policy: { grantRx: ["D:\\ref"], grantRw: ["D:\\s"], skipped: [] } },
    { workspace: "D:\\ü", grantRx: [], grantRw: [], tmpDir: "x", policy: { grantRx: [], grantRw: [], skipped: [{ entry: "a", why: "b" }] } },
    { workspace: "C:\\ws", grantRx: [], grantRw: [], tmpDir: "D:\\s", policy: { grantRx: [], grantRw: ["D:\\s"], skipped: [] } },
    { workspace: "/home/u", grantRx: ["/usr"], grantRw: ["/home/u/.omp"], tmpDir: "/tmp" },
    { workspace: "C:\\ws", grantRx: ["C:\\a", "C:\\b", "C:\\a"], grantRw: [], tmpDir: "C:\\b" },
  ];
  const drr: [string, string[], string[], string | null][] = [
    [DATA, [], [], DATA], ["C:\\Users\\User", [], [], DATA], [DATA + "\\notes", [], [], DATA], ["D:\\repo", ["C:\\Users\\User\\AppData"], [], DATA],
    ["D:\\repo", [], ["C:\\Users\\User\\AppData\\Roaming"], DATA], ["D:\\repo", ["C:\\Users\\User\\.omp"], [DATA + "\\lane-runtime\\v1"], DATA],
    ["C:\\Users\\User", [], [], null], ["c:/users/user/appdata/roaming/lucid/", [], [], DATA], ["D:\\repo", [], [], ""],
    ["D:\\repo", ["C:\\", "C:\\Users"], ["C:\\"], DATA + "\\"], ["D:\\ü", [], [], "D:\\ü\\data"],
  ];
  return {
    sandboxControlView: viewInputs.map((i, k) => ({ input: j(i), output: j(views[k]) })),
    mxcHostPrepSteps: views.map((v) => ({ input: j(v), output: j(m.mxcHostPrepSteps(v)) })),
    userTurnedSandboxOff: ([["off", false], ["off", true], [null, false], [null, true], ["auto", false], ["auto", true], ["OFF", false], ["", false], ["off ", false], ["ö", false]] as [string | null, boolean][])
      .map(([mode, p]) => ({ input: { mode, policyRequiresIsolation: p }, output: m.userTurnedSandboxOff((mode ?? undefined) as m.SandboxWindowsMode | undefined, p) })),
    planModeChange: views.flatMap((v) => reqs.map((r) => ({ input: { req: r, view: j(v) }, output: m.planModeChange(r, v) }))),
    refuseGrantPath: grantPaths.flatMap((p) => [DATA, null].map((d) => ({ input: { path: p, home: HOME, dataRoot: d }, output: m.refuseGrantPath(p, HOME, d) }))),
    dataRootRefusal: drr.map(([w, rw, rx, d]) => ({ input: { workspace: w, grantRw: rw, grantRx: rx, dataRoot: d }, output: m.dataRootRefusal(w, rw, rx, d) })),
    refuseUserFolderAdd: views.map((v) => ({ input: j(v), output: m.refuseUserFolderAdd(v) })),
    expandPolicyPath: expandRaw.map((r) => ({ input: { raw: r, env: Object.entries(envA).map(([k, v]) => [k, v ?? null]), home: "C:\\Users\\U" }, output: m.expandPolicyPath(r, envA, "C:\\Users\\U") })),
    policyFolderPlan: planInputs.map((i) => {
      const ex = new Set(i.existing);
      return { input: { ...i, env: Object.entries(i.env) }, output: m.policyFolderPlan({ ...i, isDir: (p) => ex.has(p.toLowerCase()) }) };
    }),
    runtimeFolderView: rtInputs.map((i) => ({ input: j(i), output: m.runtimeFolderView(i) })),
  };
}
