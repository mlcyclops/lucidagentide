// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for native/crates/lucid-ui/src/areas/settings/security/. Runs the TypeScript spec (the pure
// renderer modules named below) over fixed inputs and writes inputs and outputs to golden.json, read by
// native/crates/lucid-ui/tests/settings_secpanels.rs.
//   /home/alex/pr769m/bun/bin/bun native/fixtures/lucid-ui/settings/secpanels/gen.ts

import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { renderSandboxSection } from "../../../../../desktop/renderer/sandbox_panel.ts";
import { freshFindings, splitReviewed } from "../../../../../desktop/renderer/sec_review.ts";
import {
  classifyTurnFailure, fmtLatency, hostOf, netLabel, type NetSample, probeTargetFor, readinessPending, shouldHoldToast,
  standbyVerdict, summarizeNet,
} from "../../../../../desktop/renderer/net_status.ts";
import { classifyGpu, classifyRenderer, parseElectronGpu, shortGpuName, softwareByFeatureStatus } from "../../../../../desktop/renderer/gpu_probe.ts";
import {
  baseTier, capGraph, capTier, createFrameGovernor, graphOpts, mayStepDown, normalizePerfMode, PERF_TIERS, pollDelay,
  resolveTier, stepDownTier, supportedTier, windowVerdict,
} from "../../../../../desktop/renderer/perf_tier.ts";
import { warmStep } from "../../../../../desktop/renderer/config_warm.ts";
import { decideGovOnboarding, planGovSetup } from "../../../../../desktop/renderer/gov_onboarding.ts";
import { budgetWindowState, providerBudgetRows, providerForModel, providerHasApiKey, providerKeywords } from "../../../../../desktop/renderer/budget_gate.ts";
import { fmtMemMB, isSystemStatus, machineLine } from "../../../../../desktop/renderer/system_guard.ts";
import { personalStatTiles } from "../../../../../desktop/renderer/personal_stats.ts";
import {
  fmtMs, fmtTokens, fmtUsd, meterBadge, meterRows, modelRows, newMeter, onHealth, onOutput, onToolEnd, onToolStart,
  onTurnEnd, onUsage, toolRows,
} from "../../../../../desktop/renderer/token_meter.ts";

const here = dirname(new URL(import.meta.url).pathname);
// undefined -> null so JSON keeps the key.
const j = (v: unknown): unknown => JSON.parse(JSON.stringify(v, (_k, x) => (x === undefined ? null : x)));

// ── sandbox: the accordion's visible text (tags and whitespace removed) ──
// Tags are removed until none is left, then each entity is decoded once in one pass, so decoding cannot
// create a tag and "&amp;lt;" stays "&lt;".
const ENTITY: Record<string, string> = { "&lt;": "<", "&gt;": ">", "&quot;": "\"", "&#39;": "'", "&amp;": "&" };
const decode = (h: string): string => {
  let prev: string;
  do {
    prev = h;
    h = h.replace(/<[^>]*>/g, "");
  } while (h !== prev);
  return h.replace(/&(?:lt|gt|quot|#39|amp);/g, (m) => ENTITY[m]!);
};
const iso = { backend: "bwrap", isolated: true, disclosed: false, platform: "linux", execBlocked: null, proxied: true, at: "t" };
const win = { backend: "noop", isolated: false, disclosed: true, platform: "win32", execBlocked: null, proxied: false, at: "t" };
const ctl = { available: true, userOff: false, policyLocked: false, registered: false };
const grants = [
  { path: "C:\\Users\\a\\Data", mode: "rx", grantedAt: "2026-11-02T10:00:00Z", reason: "added by you in the Security panel" },
  { path: "D:\\Out <x>", mode: "rw", grantedAt: "2026-11-03T10:00:00Z", reason: "" },
  { path: "E:\\Old", mode: "rx", grantedAt: "2025-01-01T00:00:00Z", reason: "legacy", unconfirmed: true },
];
const folders = [{ path: "C:\\work", mode: "rw", why: "the workspace" }, { path: "C:\\Program Files\\LUCID", mode: "rx", why: "LUCID's runtime" }];
const sandboxCases: [string, unknown][] = [
  ["null", null],
  ["no-state", { state: null, egressBlocks: [] }],
  ["isolated-bwrap", { state: iso, egressBlocks: [] }],
  ["isolated-mxc-tier", { state: { ...iso, backend: "mxc", tier: "base-container" }, egressBlocks: [] }],
  ["isolated-network-off", { state: { ...iso, backend: "seatbelt", proxied: false }, egressBlocks: [] }],
  ["isolated-blocks", { state: iso, egressBlocks: [{ host: "evil.example", channel: "dns", type: "txt", reason: "not in egress policy", at: "t" }, { host: "x.io:443", channel: "connect", type: "c", reason: "denied", at: "t" }] }],
  ["blocked", { state: { ...iso, backend: null, isolated: false, execBlocked: "no bwrap installed", proxied: false }, egressBlocks: [] }],
  ["generic-not-isolated", { state: win, egressBlocks: [] }],
  ["fallback-headline", { state: { ...win, fallback: [{ kind: "mxc-refused", detail: "hash mismatch" }, { kind: "helper-missing", detail: "no helper" }, { kind: "x", detail: "third" }] }, egressBlocks: [] }],
  ["fallback-unknown-kind", { state: { ...win, fallback: [{ kind: "brand-new", detail: "why" }] }, egressBlocks: [] }],
  ["user-off", { state: win, egressBlocks: [], control: { ...ctl, userOff: true, registered: true } }],
  ["user-off-unregistered", { state: win, egressBlocks: [], control: { ...ctl, userOff: true } }],
  ["on-switch", { state: { ...iso, backend: "appcontainer" }, egressBlocks: [], control: ctl }],
  ["policy-locked", { state: { ...iso, backend: "appcontainer" }, egressBlocks: [], control: { ...ctl, policyLocked: true, foldersLocked: true } }],
  ["prep-first", { state: { ...win, fallback: [{ kind: "mxc-prep-pending", detail: "two steps left" }] }, egressBlocks: [], control: { ...ctl, mxc: { staged: true, tier: "appcontainer-dacl", prepNeeded: ["prepare-system-drive", "prepare-null-device"], loopbackNeeded: true, bootTask: false } } }],
  ["prep-one-step", { state: iso, egressBlocks: [], control: { ...ctl, mxc: { staged: true, tier: "weird-tier", prepNeeded: ["prepare-null-device"], loopbackNeeded: false, bootTask: true } } }],
  ["prep-done", { state: iso, egressBlocks: [], control: { ...ctl, mxc: { staged: true, prepNeeded: [], loopbackNeeded: false, bootTask: true } } }],
  ["prep-done-notask", { state: iso, egressBlocks: [], control: { ...ctl, mxc: { staged: true, tier: "appcontainer-bfs", prepNeeded: [], loopbackNeeded: false } } }],
  ["grants-only", { state: null, egressBlocks: [], grants }],
  ["one-grant-only", { state: null, egressBlocks: [], grants: grants.slice(0, 1) }],
  ["ctl-only", { state: null, egressBlocks: [], control: ctl }],
  ["full", { state: { ...iso, backend: "appcontainer" }, egressBlocks: [], grants, control: ctl, runtimeFolders: folders }],
];
const sandbox = sandboxCases.map(([name, input]) => {
  const h = renderSandboxSection(input as never);
  return { name, input, text: decode(h).replace(/\s+/g, ""), open: h.includes('class="acc open"') };
});

// ── sec_review ──
const fresh = ([[10, null], [10, 4], [3, 9], [-2, null], [7, Number.NaN], [5, -3], [8, 8]] as [number, number | null][]).map(([t, s]) => ({ total: t, seen: Number.isNaN(s) ? "nan" : s, out: freshFindings(t, s) }));
const split = (() => {
  const rows = [{ artifact_id: "a" }, { artifact_id: "b" }, { artifact_id: "" }, { other: "c" }, { artifact_id: 7 }];
  const acks = { a: { at: "t" }, "7": { at: "t", reviewer: "x" }, c: { at: "t" } };
  const r = splitReviewed(rows as never, acks);
  return { rows, acks, active: r.active, reviewed: r.reviewed };
})();

// ── net_status ──
const S = (ok: boolean, ms: number | null, at: number): NetSample => ({ at, ok, ms });
const seqs: [string, NetSample[]][] = [
  ["empty", []],
  ["one-fail", [S(false, null, 1)]],
  ["two-fail", [S(false, null, 1), S(false, null, 2)]],
  ["lone-drop", [S(true, 80, 1), S(true, 90, 2), S(true, 85, 3), S(false, null, 4)]],
  ["online", [S(true, 80, 1), S(true, 120, 2), S(true, 95, 3), S(true, 101, 4)]],
  ["slow", [S(true, 900, 1), S(true, 1200, 2), S(true, 850, 3)]],
  ["lossy", [S(true, 80, 1), S(false, null, 2), S(true, 90, 3), S(false, null, 4), S(true, 85, 5), S(true, 70, 6)]],
  ["long", Array.from({ length: 20 }, (_, i) => S(i % 5 !== 0, i % 5 !== 0 ? 50 + i * 7 : null, i))],
  ["even-median", [S(true, 81, 1), S(true, 84, 2)]],
];
const summaries = seqs.map(([name, samples]) => ({ name, samples, view: j(summarizeNet(samples, "api.anthropic.com")) }));
const latencies = [null, 0, 84.4, 84.5, 999, 999.6, 1000, 1250, 12345, Number.POSITIVE_INFINITY].map((ms) => ({ ms: ms === Number.POSITIVE_INFINITY ? "inf" : ms, out: fmtLatency(ms) }));
const views = summaries.map((s) => s.view);
const labels = [...views.flatMap((v, i) => [{ view: i, online: true }, { view: i, online: false }]), { view: null, online: true }, { view: null, online: false }]
  .map((c) => ({ ...c, out: netLabel(c.view === null ? null : (views[c.view] as never), c.online) }));
const reasons = ["", "getaddrinfo ENOTFOUND api.anthropic.com", "socket hang up", "UND_ERR_CONNECT_TIMEOUT", "UND_ERR_X1", "fetch failed", "acp: initialize timed out after 30s", "acp: session/new timed out",
  "ACP: SESSION/SET_MODE timed out", "acp: spawn failed to start", "request timed out", "429 Too Many Requests", "Connection was reset", "dns lookup failed", "the DNSSEC thing", "TLS handshake failed", "ECONNRESETX", "network is unreachable"];
const failures = reasons.flatMap((reason) => [0, 4, 5, 6].flatMap((v) => [true, false].map((online) => ({ reason, view: v, online, out: classifyTurnFailure({ reason, view: views[v] as never, browserOnline: online }) }))));
const readiness = [[false, false, false, false], [true, false, true, true], [true, true, false, false], [true, true, true, false], [true, true, true, true]]
  .map(([engine, network, models, settings]) => ({ r: { engine, network, models, settings }, out: readinessPending({ engine: !!engine, network: !!network, models: !!models, settings: !!settings }) }));
const standby = [] as unknown[];
for (const cause of ["network", "starting"] as const) for (const v of [null, 1, 4, 5]) for (const online of [true, false]) for (const modelsReady of [true, false]) for (const waitedMs of [1000, 20000]) for (const attempts of [0, 2]) {
  standby.push({ cause, view: v, online, modelsReady, waitedMs, attempts, out: standbyVerdict({ cause, view: v === null ? null : (views[v] as never), browserOnline: online, modelsReady, waitedMs, attempts }) });
}
const toasts = [
  { tone: "warn", title: "Model slow", desc: "The reply is late" }, { tone: "danger", title: "Turn failed", desc: "no answer" },
  { tone: "info", title: "Saved", desc: "ok" }, { tone: "warn", title: "Call BLOCKED", desc: "x" }, { tone: "danger", title: "x", desc: "Needs your approval" },
  { tone: "warn", title: "Gateway", desc: "a gate refused" }, { title: "plain", desc: "none" },
].flatMap((t) => [1, 4, 6].flatMap((v) => [true, false].map((online) => ({ toast: t, view: v, online, out: shouldHoldToast(t, views[v] as never, online) }))));
const probes = [
  ["claude-opus-4", {}], ["anthropic/claude", {}], ["fable-1", {}], ["gemini-2.5-pro", {}], ["google/x", {}], ["grok-4", {}], ["xai/x", {}], ["openrouter/auto", {}],
  ["gpt-5", {}], ["openai/o3", {}], ["o4-mini", {}], ["codex-mini", {}], ["proto1", {}], ["llama3", {}], ["asksage/gpt-4o", { asksageBase: "https://api.civ.asksage.ai/server" }], ["asksage/gpt-4o", {}],
  ["claude", { override: "https://probe.example/x" }], ["foo-o9", {}], ["foo/o1", {}], ["xo1", {}],
].map(([model, opts]) => ({ model, opts, out: probeTargetFor(model as string, opts as never) }));
const hosts = ["https://api.anthropic.com", "http://www.msftconnecttest.com/connecttest.txt", "https://Probe.Example:8443/x?y", "not a url", "https://user:pw@h.io/p", "https://API.Anthropic.com:443/v1", "http://Probe.example:80/x", "https://h.io:80/", "http://h.io:443", "HTTPS://Up.IO:443"].map((u) => ({ url: u, out: hostOf(u) }));

// ── gpu_probe ──
const renderers = ["Google SwiftShader", "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero) (0x0000C0DE)), SwiftShader driver)", "llvmpipe (LLVM 15.0.7, 256 bits)",
  "ANGLE (Microsoft, Microsoft Basic Render Driver Direct3D11 vs_5_0 ps_5_0, D3D11)", "ANGLE (Intel, Intel(R) UHD Graphics 620 (0x00005917) Direct3D11 vs_5_0 ps_5_0, D3D11)",
  "ANGLE (Intel, Intel(R) Iris(R) Xe Graphics (0x00009A49) Direct3D11 vs_5_0 ps_5_0, D3D11)", "ANGLE (Intel, Intel(R) Arc(TM) Graphics (0x00007D55) Direct3D11 vs_5_0 ps_5_0, D3D11)",
  "Mesa Intel(R) UHD Graphics 620 (KBL GT2)", "ANGLE (AMD, AMD Radeon(TM) Graphics (0x00001638) Direct3D11 vs_5_0 ps_5_0, D3D11)", "ANGLE (AMD, AMD Radeon(TM) RX Vega 10 Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)",
  "ANGLE (AMD, AMD Radeon 780M Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)", "ANGLE (Apple, ANGLE Metal Renderer: Apple M1, Unspecified Version)", "ANGLE (Qualcomm, Adreno (TM) 690, OpenGL ES 3.2)", "Mali-G78",
  "ANGLE (NVIDIA, NVIDIA GeForce RTX 4070 (0x00002786) Direct3D11 vs_5_0 ps_5_0, D3D11)", "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Laptop GPU (0x00002560) Direct3D11 vs_5_0 ps_5_0, D3D11)",
  "NVIDIA GeForce GTX 1080/PCIe/SSE2", "ANGLE (NVIDIA, NVIDIA RTX A4000 Direct3D11 vs_5_0 ps_5_0, D3D11)", "ANGLE (AMD, AMD Radeon RX 6800 XT Direct3D11 vs_5_0 ps_5_0, D3D11)", "AMD Radeon Pro 5500M OpenGL Engine",
  "ANGLE (Apple, ANGLE Metal Renderer: Apple M2 Max, Unspecified Version)", "ANGLE (Apple, ANGLE Metal Renderer: Apple M3 Pro, Unspecified Version)",
  "ANGLE (Intel, Intel(R) Arc(TM) A770 Graphics (0x000056A0) Direct3D11 vs_5_0 ps_5_0, D3D11)", "", "   ", "WebKit WebGL", "Radeon (R) Pro VII", "AMD Radeon R9 290", "Arc(TM) B580",
  "Acme Inc. GPU", "Acme Inc.GPU", "AMD Radeon Graphics Something Else Long Name Here XYZ", "Mesa DRI Intel(R) HD Graphics 520 (Skylake GT2)", "ATI Mobility", "PowerVR Rogue GE8320", "Quadro P2000",
  "Something Metal", "X Corporation OpenGL Engine", "ANGLE (only)", "Apple M1 Ultra"];
const gpuNames = renderers.map((r) => ({ r, cls: classifyRenderer(r), short: shortGpuName(r) }));
const statuses = [null, {}, { gpu_compositing: "enabled", webgl: "enabled" }, { gpu_compositing: "disabled_software" }, { gpu_compositing: "unavailable_software" }, { webgl: "unavailable_off" }, { webgl: "enabled_readback", gpu_compositing: "enabled" }, { webgl: "disabled_off" }]
  .map((s) => ({ s, out: softwareByFeatureStatus(s as never) }));
const rawGpu = [null, 5, "x", { featureStatus: { a: "enabled", b: 3 }, devices: [{ vendorId: 4318, deviceId: 1, active: true }, { vendorId: "x", deviceId: 1 }, null], glRenderer: "", glVendor: "NVIDIA" }, { devices: "no" }];
const parsed = rawGpu.map((raw) => ({ raw, out: j(parseElectronGpu(raw)) }));
const gpuCases = [
  { renderer: "ANGLE (NVIDIA, NVIDIA GeForce RTX 4070 Direct3D11 vs_5_0 ps_5_0, D3D11)", electron: null },
  { renderer: "ANGLE (NVIDIA, NVIDIA GeForce RTX 4070 Direct3D11 vs_5_0 ps_5_0, D3D11)", electron: { featureStatus: { gpu_compositing: "disabled_software" }, devices: [], glRenderer: null, glVendor: null } },
  { renderer: null, webglMissing: true, electron: null },
  { renderer: "WebKit WebGL", electron: { featureStatus: {}, devices: [], glRenderer: "Mesa Intel(R) UHD Graphics 620", glVendor: null } },
  { renderer: "WebKit WebGL", electron: { featureStatus: {}, devices: [{ vendorId: 0x10de, deviceId: 1, active: false }, { vendorId: 0x1414, deviceId: 2, active: true }], glRenderer: null, glVendor: null } },
  { renderer: null, electron: { featureStatus: {}, devices: [{ vendorId: 0x1002, deviceId: 1, active: true }], glRenderer: null, glVendor: null } },
  { renderer: null, electron: { featureStatus: {}, devices: [{ vendorId: 0x8086, deviceId: 1, active: false }], glRenderer: null, glVendor: null } },
  { renderer: null, electron: null },
].map((c) => ({ input: c, out: j(classifyGpu(c as never)) }));

// ── perf_tier ──
const sig = (o: object) => ({ onBattery: false, batteryLevel: null, cores: null, reducedMotion: false, gpu: null, ...o });
const sigs = [sig({}), sig({ gpu: "software" }), sig({ onBattery: true, batteryLevel: 0.2 }), sig({ onBattery: true, batteryLevel: 0.5 }), sig({ onBattery: true }), sig({ cores: 4 }), sig({ cores: 0 }), sig({ cores: 8, gpu: "discrete" }),
  sig({ reducedMotion: true, gpu: "discrete" }), sig({ gpu: "integrated" })];
const modes = ["auto", "full", "reduced", "minimal", "ultra", "cinematic"];
const tiers = modes.flatMap((mode) => sigs.map((s, i) => ({ mode, sig: i, out: resolveTier(mode as never, s as never) })));
const perf = {
  signals: sigs, tiers,
  normalize: ["auto", "ultra", "x", "", null, "FULL"].map((r) => ({ raw: r, out: normalizePerfMode(r) })),
  base: PERF_TIERS.map((t) => ({ t, base: baseTier(t), down: stepDownTier(t), opts: graphOpts(t), caps: [null, ...PERF_TIERS].map((c) => capTier(t, c)),
    polls: [[1000, false], [1000, true], [250, true]].map(([b, h]) => pollDelay(b as number, t, h as boolean)) })),
  supported: PERF_TIERS.flatMap((t) => [10, 16.7, 25, 40, 80].map((m) => ({ t, mean: m, out: supportedTier(t, m, (x) => (x === "cinematic" ? 33.3 : 16.7)) }))),
  windows: [[5, 3, 3500], [10, 6, 3000], [10, 5, 3000], [12, 2, 2999], [9, 9, 9000]].map(([f, s, ms]) => ({ frames: f, slow: s, sum: ms, out: windowVerdict(f!, s!, ms!) })),
  step: [[0, -1e18], [7999, 0], [8000, 0]].map(([n, l]) => ({ now: n, last: l, out: mayStepDown(n!, l!) })),
  governor: [
    { name: "ok", frames: Array.from({ length: 250 }, (_, i) => [2000 + i * 17, 17, 16.7]) },
    { name: "miss-twice", frames: Array.from({ length: 300 }, (_, i) => [2000 + i * 40, 40, 16.7]) },
    { name: "stall", frames: [[2500, 300, 16.7], ...Array.from({ length: 100 }, (_, i) => [2600 + i * 40, 40, 16.7])] },
    { name: "hold", hold: 3000, frames: Array.from({ length: 300 }, (_, i) => [2000 + i * 40, 40, 16.7]) },
  ].map((g) => {
    const gov = createFrameGovernor(0);
    const verdicts: string[] = [];
    g.frames.forEach(([now, ms, b], i) => { if (g.hold !== undefined && i === 10) gov.hold(g.hold); verdicts.push(gov.sample(now!, ms!, b!)); });
    return { ...g, verdicts, stats: gov.stats() };
  }),
  cap: (() => {
    const data = { nodes: [{ id: "a", count: 1 }, { id: "b", count: 5 }, { id: "c", count: 5 }, { id: "d", count: 2 }], edges: [{ from: "a", to: "b" }, { from: "b", to: "c" }, { from: "c", to: "d" }] };
    return [null, 2, 4, 9].map((c) => ({ cap: c, data, out: capGraph(data as never, c) }));
  })(),
};

// ── config_warm, gov, budget ──
const warm = [] as unknown[];
for (const tries of [0, 3, 6, 9]) for (const live of [true, false]) for (const nc of [true, false]) for (const prov of [true, false]) warm.push({ tries, live, newCycle: nc, hasProvider: prov, out: warmStep(tries, live, nc, 6, prov) });
const gov = {
  decide: [[true, true], [true, false], [false, true], [false, false]].map(([d, m]) => ({ decided: d, managed: m, out: decideGovOnboarding({ decided: !!d, managedGovLocked: !!m }) })),
  plan: [["", ""], ["  k  ", ""], ["", " https://x/ "], ["key", "https://api.asksage.ai/server"]].map(([key, base]) => ({ key, base, out: planGovSetup({ key: key!, base: base! }) })),
};
const auth = { gateway: [{ id: "asksage", keySet: true }], majors: [{ id: "anthropic", keySet: false }, { id: "openai", keySet: true }], others: [{ id: "amazon-bedrock", keySet: false }, { id: "deepseek", keySet: true }] };
const bmodels = ["claude-opus-4", "amazon-bedrock/global.anthropic.claude", "gpt-5", "o3-mini", "gemini-pro", "grok-4", "deepseek-chat", "mistral/large", "asksage/x", "zzz", "Anthropic/claude"];
const budget = {
  auth,
  models: bmodels.map((m) => ({ model: m, kw: providerKeywords(m), prov: providerForModel(auth, m)?.id ?? null, key: providerHasApiKey(auth, m), keyNull: providerHasApiKey(null, m) })),
  rows: ["anthropic", "openai", "github-copilot", "mistral"].map((p) => {
    const rows = [{ label: "Claude 5h" }, { label: "claude" }, { label: "ClaudeX" }, { label: "Anthropic: weekly" }, { label: "Codex/plan" }, { label: "GPT" }, { label: "github copilot" }, { label: "copilot-x" }, { label: "mistral" }, { label: "mistralx" }];
    return { provider: p, rows, out: providerBudgetRows(rows, p).map((r) => r.label) };
  }),
  windows: [[0.25, null], [0.25, 2000], [0.25, 500], [1.5, 2000], [-0.1, 2000], [0.333, 2000], [0.005, 9e15], [0.4, 0]].map(([u, r]) => ({ used: u, resetsAt: r, out: budgetWindowState({ used: u!, resetsAt: r ?? null }, 1000) })),
};

// ── system_guard, personal_stats ──
const snaps = [
  { cpuModel: "Intel(R)  Core(TM)   i5-7200U ", cores: 4, speedMHz: 2500, cpuBusyPct: 92, memTotalMB: 8192, memFreeMB: 2150 },
  { cpuModel: "", cores: 0, speedMHz: 0, cpuBusyPct: null, memTotalMB: 0, memFreeMB: 0 },
  { cpuModel: "Apple M2", cores: 8, speedMHz: 0, cpuBusyPct: 3, memTotalMB: 16384, memFreeMB: 900 },
  { cpuModel: "x", cores: 2, speedMHz: 3456, cpuBusyPct: null, memTotalMB: 65536, memFreeMB: 10300 },
];
const sys = {
  mem: [0, -5, 512.4, 1023.6, 1024, 1536, 10239, 10240, 15000, 102400].map((mb) => ({ mb, out: fmtMemMB(mb) })),
  machine: snaps.map((s) => ({ snap: s, out: machineLine(s) })),
  valid: [null, {}, { snap: snaps[0], verdict: { level: "ok", reasons: [] }, procs: [] }, { snap: snaps[0], verdict: { level: "bad", reasons: [] }, procs: [] }, { snap: { cores: "4", memTotalMB: 1 }, verdict: { level: "ok", reasons: [] }, procs: [] }]
    .map((v) => ({ v, out: isSystemStatus(v) })),
};
const kgs = [{ kg_id: "k1", name: "Work notes", read_only: false, active: false }, { kg_id: "k2", name: "  ", read_only: true, active: false }, { kg_id: "k3", name: "Main", read_only: false, active: true }];
const statsCases = [
  { counts: null, cuiConfigured: false, cuiUnlocked: false, kgs: [], kgPages: {} },
  { counts: { personal: 3, work: 0, cui: 9 }, cuiConfigured: true, cuiUnlocked: false, kgs, kgPages: { k1: 12, k3: 0 } },
  { counts: { personal: 3, work: 0, cui: 9 }, cuiConfigured: true, cuiUnlocked: true, kgs, kgPages: { k2: 4 } },
].map((input) => ({ input, out: j(personalStatTiles(input)) }));

// ── token_meter ──
type Ev = [string, ...unknown[]];
const runMeter = (evs: Ev[]) => {
  let m = newMeter(1000);
  for (const [k, ...a] of evs) {
    if (k === "usage") m = onUsage(m, a[0] as never, a[1] as number);
    else if (k === "start") m = onToolStart(m, a[0] as string, a[1] as string, a[2] as string, a[3] as number);
    else if (k === "end") m = onToolEnd(m, a[0] as string, a[1] as number, a[2] as boolean | undefined);
    else if (k === "out") m = onOutput(m, a[0] as number, a[1] as number);
    else if (k === "health") m = onHealth(m, a[0] as number);
    else if (k === "turn") m = onTurnEnd(m, a[0] as number);
  }
  return { rows: j(meterRows(m)), tools: j(toolRows(m)), badge: meterBadge(m) };
};
const meterSeqs: { name: string; evs: Ev[] }[] = [
  { name: "cold", evs: [] },
  { name: "usage", evs: [["usage", { used: 150000, size: 200000, cost: 0 }, 2000], ["out", 1234, 2100], ["turn", 2200], ["health", 2300]] },
  { name: "danger", evs: [["usage", { used: 190000, size: 200000, cost: 0.004 }, 2000]] },
  { name: "over", evs: [["usage", { used: 250000, size: 200000, cost: 12.345 }, 2000]] },
  { name: "partial", evs: [["usage", { used: 5000, size: "x", cost: -1 }, 2000], ["usage", { used: "a", size: null, cost: null }, 2100]] },
  { name: "tools", evs: [
    ["start", "t1", "read", "a\nb.txt", 2000], ["usage", { used: 1000, size: 100000, cost: 0.5 }, 2500], ["end", "t1", 3000],
    ["start", "t2", "bash", "", 3100], ["usage", { used: 2600, size: 100000, cost: 0.6 }, 3200], ["end", "t2", 64000, true],
    ["start", "t3", "  ", "x", 70000], ["end", "t3", 69000], ["usage", { used: 900, size: 100000, cost: 0.7 }, 71000],
    ["start", "t4", "edit", "f", 72000], ["end", "nope", 73000], ["out", -5, 74000], ["out", 999999, 74000],
  ] },
];
const meter = {
  seqs: meterSeqs.map((s) => ({ ...s, out: runMeter(s.evs) })),
  models: [[], [{ model: " gpt\n5 ", inTokens: 1500, outTokens: 20, costUsd: 0.0001, turns: 1 }, { model: "", inTokens: -1, outTokens: 3, costUsd: 2, turns: 3 }, { model: "c", inTokens: 1, outTokens: 1, costUsd: 0, turns: "x" }]]
    .map((spend) => ({ spend, out: j(modelRows(spend as never)) })),
  tokens: [null, -3, 0, 999.4, 999.5, 1000, 1049, 1050, 999949, 999950, 1234567, 2.5e9].map((n) => ({ n, out: fmtTokens(n) })),
  usd: [null, -1, 0, 0.004, 0.005, 0.125, 1.005, 12.3456].map((n) => ({ n, out: fmtUsd(n) })),
  ms: [null, -1, 0, 999.4, 999.5, 1000, 1050, 59999, 60000, 61499, 61500, 3725000].map((n) => ({ n, out: fmtMs(n === null ? undefined : n) })),
};

const golden = {
  sandbox, fresh, split, summaries, latencies, labels, failures, readiness, standby, toasts, probes, hosts,
  gpuNames, statuses, parsed, gpuCases, perf, warm, gov, budget, sys, stats: statsCases, meter,
};
writeFileSync(join(here, "golden.json"), `${JSON.stringify(golden, null, 1)}\n`);
