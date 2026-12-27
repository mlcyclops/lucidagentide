// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for restore.rs and market.rs in native/crates/lucid-ui/src/areas/skills_plugins. Runs the
// TypeScript spec (plugin_restore.ts, pack_cta.ts, import_progress.ts, market_boot.ts, market_auth.ts) over the
// cases of their *.test.ts files plus edges, and writes
//   tests/skills_plugins_restore_market_golden/data.rs   `include!`d by tests/skills_plugins_restore_market_golden.rs
// Run from the repo root: bun native/fixtures/lucid-ui/skills_plugins/restore_market/gen.ts

import { mkdirSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { dirname, join } from "node:path";
import type { Entitlement } from "../../../../../harness/market/entitlement.ts";
import type { PluginKind } from "../../../../../desktop/renderer/bridge.ts";
import { PREMIUM_PLUGINS } from "../../../../../desktop/renderer/plugin_catalog.ts";
import * as R from "../../../../../desktop/renderer/plugin_restore.ts";
import { packSignInCopy, shouldResumeCheckout, type PackSignInState } from "../../../../../desktop/renderer/pack_cta.ts";
import { formatImportLine, type ImportLineInput } from "../../../../../desktop/renderer/import_progress.ts";
import { buildSignInUrl, chooseMarketMode, type MarketBootConfig } from "../../../../../desktop/renderer/market_boot.ts";
import { parseAuthCallback } from "../../../../../desktop/renderer/market_auth.ts";

const here = dirname(new URL(import.meta.url).pathname);
const crate = join(here, "../../../../crates/lucid-ui");
const HEADER = "// Copyright (c) 2026 TechLead 187 LLC\n// SPDX-License-Identifier: BUSL-1.1\n";

function rs(s: string): string {
  let out = '"';
  for (const ch of s) {
    const c = ch.codePointAt(0)!;
    if (ch === "\\") out += "\\\\";
    else if (ch === '"') out += '\\"';
    else if (c < 0x20 || c === 0x7f || (c >= 0x80 && c < 0xa0)) out += `\\u{${c.toString(16)}}`;
    else out += ch;
  }
  return out + '"';
}
const opt = (s: string | null | undefined) => (s == null ? "None" : `Some(${rs(s)})`);
const strs = (xs: readonly string[]) => `&[${xs.map(rs).join(", ")}]`;
const f = (x: number) => (Number.isNaN(x) ? "f64::NAN" : x === Infinity ? "f64::INFINITY" : x === -Infinity ? "f64::NEG_INFINITY" : `${Number.isInteger(x) ? String(x).replace(/\B(?=(\d{3})+$)/g, "_") : x}_f64`);
const optf = (x: number | undefined) => (x === undefined ? "None" : `Some(${f(x)})`);
const b = (x: boolean) => (x ? "true" : "false");
const out: string[] = [];
const table = (decl: string, rows: string[]) => out.push(`${decl} = &[\n${rows.map((r) => `    ${r},`).join("\n")}\n];\n`);

// ── plugin_restore.ts ──
const NOW = "2026-11-23T10:00:00.000Z";
const ids = [...PREMIUM_PLUGINS.map((p) => p.id), "my-private-tool", ""];
table("const RESTORABLE: &[(&str, Option<&str>)]", ids.map((id) => `(${rs(id)}, ${opt(R.restorableStoreItem(id)?.name)})`));

type Ans = R.EntitlementAnswer;
type Case = { items: [string, "ok" | "missing" | "broken"][]; signedIn: boolean; storeReachable: boolean; ents: [string, Ans][]; givenUp: string[]; manual: boolean };
const active = (packId: string, o: Partial<Entitlement> = {}): Entitlement => ({ packId, state: "active", ...o });
const base: Case = { items: [], signedIn: true, storeReachable: true, ents: [], givenUp: [], manual: false };
const broken = (...xs: string[]) => xs.map((id) => [id, "missing"] as [string, "missing"]);
const allIds = PREMIUM_PLUGINS.map((p) => p.id);
const cases: Case[] = [
  { ...base, items: [...broken("world-christmas", "pathfinder"), ["world-golf", "ok"]], ents: [["world-christmas", active("world-christmas")], ["pathfinder", active("pathfinder")]] },
  { ...base, items: broken("world-christmas"), signedIn: false },
  { ...base, items: broken("world-christmas"), signedIn: false, storeReachable: false },
  { ...base, items: broken("world-christmas"), ents: [["world-christmas", "unreachable"]] },
  { ...base, items: broken("world-christmas") },
  { ...base, items: broken("world-christmas", "world-golf", "pathfinder"), ents: [["world-christmas", null], ["world-golf", active("world-golf", { expiresAt: "2026-01-01T00:00:00.000Z" })], ["pathfinder", { packId: "pathfinder", state: "expired" }]] },
  { ...base, items: broken("world-christmas"), ents: [["world-christmas", active("world-christmas", { expiresAt: "2027-01-01T00:00:00.000Z" })]] },
  { ...base, items: broken("world-christmas"), ents: [["world-christmas", active("world-christmas", { expiresAt: NOW })]] },
  { ...base, items: broken("world-christmas"), ents: [["world-christmas", active("world-christmas", { expiresAt: "" })]] },
  { ...base, items: broken("world-christmas"), ents: [["world-christmas", { packId: "world-christmas", state: "none" }]] },
  { ...base, items: broken("my-private-tool", "bundle-sponsor") },
  { ...base, items: broken("world-christmas"), ents: [["world-christmas", active("world-christmas")]], givenUp: ["world-christmas"] },
  { ...base, items: broken("world-christmas"), ents: [["world-christmas", active("world-christmas")]], givenUp: ["world-christmas"], manual: true },
  { ...base, items: allIds.map((id, i) => [id, i % 3 === 0 ? "broken" : "missing"]), ents: allIds.map((id) => [id, active(id)]) },
  { ...base, items: allIds.map((id) => [id, "missing"]), storeReachable: false },
];
const ans = (a: Ans) =>
  a === "unreachable" ? "A::Unreachable" : a === null ? "A::NoRecord" : `A::Record(${rs(a.state)}, ${opt(a.expiresAt)})`;
table(
  "const PLAN: &[Plan]",
  cases.map((c) => {
    const p = R.planRestore(c.items.map(([id, status]) => ({ id, status })), {
      signedIn: c.signedIn, storeReachable: c.storeReachable, entitlements: new Map(c.ents), nowIso: NOW, givenUp: new Set(c.givenUp), manual: c.manual,
    });
    return `Plan { items: &[${c.items.map(([i, s]) => `(${rs(i)}, ${rs(s)})`).join(", ")}], signed_in: ${b(c.signedIn)}, store_reachable: ${b(c.storeReachable)}, ents: &[${c.ents.map(([i, a]) => `(${rs(i)}, ${ans(a)})`).join(", ")}], given_up: ${strs(c.givenUp)}, manual: ${b(c.manual)}, want: [${[p.install, p.signin, p.offline, p.notEntitled, p.notInStore].map(strs).join(", ")}] }`;
  }),
);
out.push(`const NOW: &str = ${rs(NOW)};\n`);

const kindsCases: PluginKind[][] = [["world"], ["world", "world"], ["server", "web"], ["world", "server"], ["daemon"], [], ["web", "world", "world"]];
table("const NOUN: &[(&[&str], &str)]", kindsCases.map((k) => `(${strs(k)}, ${rs(R.purchaseNoun(k))})`));
const nameCases: [string[], number][] = [[["A"], 3], [["A", "B"], 3], [["A", "B", "C"], 3], [["A", "B", "C", "D", "E"], 3], [[], 3], [["A", "B", "C", "D"], 3], [["A", "B", "C"], 2], [["A", "B"], 1]];
table("const NAMES: &[(&[&str], usize, &str)]", nameCases.map(([n, m]) => `(${strs(n)}, ${m}, ${rs(R.nameList(n, m))})`));

type NK = { name: string; kind: PluginKind };
const nkSets: NK[][] = [
  [{ name: "Christmas", kind: "world" }, { name: "Golf", kind: "world" }],
  [{ name: "Pathfinder", kind: "server" }],
  [{ name: "X", kind: "web" }],
  [{ name: "A", kind: "world" }, { name: "B", kind: "daemon" }, { name: "C", kind: "web" }, { name: "D", kind: "world" }],
];
const nameSets = [["Christmas", "Golf"], ["Christmas"], ["X", "Y"], ["My World"], ["A", "B", "C", "D", "E"]];
const copyRows: string[] = [];
const nk = (xs: NK[]) => `&[${xs.map((x) => `(${rs(x.name)}, ${rs(x.kind)})`).join(", ")}]`;
for (const s of nkSets) {
  for (const [fn, c] of [["restored", R.restoredCopy(s)], ["repaired", R.repairedCopy(s)]] as const) copyRows.push(`(${rs(fn)}, ${nk(s)}, ${rs(c.title)}, ${rs(c.desc)})`);
}
for (const s of nameSets) {
  const asNk = s.map((name) => ({ name, kind: "web" as PluginKind }));
  for (const [fn, c] of [["pending_signed_out", R.pendingCopy(s, true)], ["pending_offline", R.pendingCopy(s, false)], ["not_entitled", R.notEntitledCopy(s)], ["not_in_store", R.notInStoreCopy(s)]] as const) {
    copyRows.push(`(${rs(fn)}, ${nk(asNk)}, ${rs(c.title)}, ${rs(c.desc)})`);
  }
}
table("const COPY: &[CopyRow]", copyRows);

const rep = (id: string, at: string) => ({ id, name: id, kind: "world" as PluginKind, version: "1.0.0", at });
const list = [rep("world-a", "2026-11-23T10:00:00.000Z"), rep("world-b", "2026-11-23T10:05:00.000Z")];
const repCases: [typeof list, string | null][] = [
  [list, null], [list, "2026-11-23T10:00:00.000Z"], [list, "2026-11-23T10:05:00.000Z"], [[], "2026-11-23T09:00:00.000Z"], [[], null],
  [[list[1], list[0]], null], [list, ""],
];
table(
  "const REPAIRS: &[RepairRow]",
  repCases.map(([l, s]) => `(&[${l.map((r) => `(${rs(r.id)}, ${rs(r.at)})`).join(", ")}], ${opt(s)}, ${strs(R.unseenRepairs(l, s).map((r) => r.id))}, ${opt(R.newestRepairAt(l, s))})`),
);
const idRaw: (string | null)[] = ['["world-christmas","pathfinder"]', '["../evil", 3, "ok-id"]', "{not json", null, "", '{"a":1}', '["a","a","-x","A","x".concat]', '["a","a","-x","A",""]', ` ["${"a".repeat(64)}","${"b".repeat(65)}"] `, '"str"'];
table("const ID_LIST: &[(Option<&str>, &[&str])]", idRaw.map((r) => `(${opt(r)}, ${strs([...R.parseIdList(r)])})`));

// ── market_boot.ts ──
const modes: (MarketBootConfig | null)[] = [
  { functionsBaseUrl: "https://f.example" }, {}, null, { mode: "stub" }, { mode: "off", functionsBaseUrl: "https://f.example" }, { mode: "firebase" },
  { mode: "firebase", functionsBaseUrl: "https://f.example" }, { mode: "stub", functionsBaseUrl: "https://f.example" }, { functionsBaseUrl: "" }, { mode: "firebase", functionsBaseUrl: "" },
];
table(
  "const MODE: &[(bool, Option<&str>, Option<&str>, &str)]",
  modes.map((m) => `(${b(m !== null)}, ${opt(m?.mode)}, ${opt(m?.functionsBaseUrl)}, ${rs(chooseMarketMode(m))})`),
);
const urls: [string | undefined, string | undefined, string, boolean][] = [
  ["https://lucid-agent.web.app/signin", "buyer@x.com", "lucid://auth", false],
  ["https://lucid-agent.web.app/signin", undefined, "lucid://auth", true],
  [undefined, undefined, "lucid://auth", false],
  ["not a url", undefined, "lucid://auth", false],
  ["", "a@b.c", "lucid://auth", false],
  ["https://S.example", "a b+c@x.com", "lucid://auth", false],
  ["https://s.example:443/signin?x=1&redirect_uri=old&redirect_uri=old2#frag", "", "lucid://auth", true],
  ["http://s.example:8080/a/b?q=a%20b+c", "é@x.com", "lucid://auth?x=1", false],
  ["https://s.example/signin?drive=0", undefined, "lucid://auth", true],
];
table(
  "const SIGN_IN_URL: &[UrlRow]",
  urls.map(([u, e, r, d]) => `(${opt(u)}, ${opt(e)}, ${rs(r)}, ${b(d)}, ${rs(buildSignInUrl(u, e, r, d))})`),
);

// ── market_auth.ts ──
const ANOW = 1_700_000_000_000;
const expSec = (d: number) => Math.floor(ANOW / 1000) + d;
const authUrls = [
  "lucid://auth?token=abc.def&email=buyer%40x.com&exp=1700000900", "lucid://auth?token=t", "lucid://auth?token=t&refresh=r3fr3sh",
  "https://auth?token=t", "lucid://open?token=t", "lucid://auth?email=x", "not a url",
  `lucid://auth?token=t&drive_token=ya29.x&drive_exp=${expSec(3600)}`, "lucid://auth?token=t&drive_token=ya29.x",
  "LUCID://AUTH?token=t", "lucid:auth?token=t", "lucid:///auth?token=t", "lucid://auth/?token=t&exp=-5", "lucid://auth?token=t&exp=abc",
  "lucid://auth?token=t&exp=0x10", "lucid://auth?token=t&exp=%201.5%20", "lucid://auth?token=&email=", "lucid://auth?token=a+b%2Bc&token=second",
  "lucid://auth#token=t", "lucid://auth?token=t&exp=Infinity", "lucid://auth?token=t&exp=1e9&drive_token=d&drive_exp=",
];
table(
  "const AUTH: &[(&str, Option<Rec>)]",
  authUrls.map((u) => {
    const r = parseAuthCallback(u, ANOW);
    return `(${rs(u)}, ${r ? `Some(Rec { id_token: ${rs(r.idToken)}, email: ${opt(r.email)}, expires_at: ${f(r.expiresAt)}, refresh_token: ${opt(r.refreshToken)}, drive_token: ${opt(r.driveToken)}, drive_expires_at: ${optf(r.driveExpiresAt)} })` : "None"})`;
  }),
);
out.push(`const AUTH_NOW: f64 = ${f(ANOW)};\n`);

// ── pack_cta.ts ──
const T0 = 1_000_000;
const MAX = 15 * 60_000;
const resume: [string, number, number, boolean][] = [
  ["pk", T0, T0 + 30_000, false], ["pk", T0, T0, true], ["pk", T0, T0 + MAX + 1, false], ["pk", T0, T0 + 86_400_000, false], ["pk", T0, T0 + MAX, false],
  ["pk", T0, 999_999, false], ["pk", NaN, T0, false], ["pk", Infinity, T0, false], ["pk", T0, NaN, false], ["pk", T0, -Infinity, false],
  ["", T0, T0 + 1000, false], ["   ", T0, T0 + 1000, false], ["\ufeff", T0, T0 + 1000, false], [" pk ", T0, T0 + 1000, false],
];
table(
  "const RESUME: &[(bool, &str, f64, f64, bool)]",
  resume.map(([id, s, n, nul]) => `(${b(nul)}, ${rs(id)}, ${f(s)}, ${f(n)}, ${b(shouldResumeCheckout(nul ? null : { packId: id, packName: "P", startedAt: s }, n))})`),
);
out.push(`const RESUME_NULL: bool = ${b(shouldResumeCheckout(null, T0))};\n`);
const packRows: string[] = [];
for (const st of ["pending", "resumed", "blocked"] as PackSignInState[]) {
  for (const name of ["Backend Engineer", "", "   ", " Data Analyst "]) {
    for (const reason of [undefined, "no sign-in URL configured", "   ", " x "]) {
      const c = packSignInCopy(st, name, reason);
      packRows.push(`(${rs(st)}, ${rs(name)}, ${opt(reason)}, ${rs(c.title)}, ${rs(c.desc)})`);
    }
  }
}
table("const PACK_COPY: &[(&str, &str, Option<&str>, &str, &str)]", packRows);

// ── import_progress.ts ──
const now = 5_000_000;
const imps: ImportLineInput[] = [
  { state: "running", messages: 3, totalMessages: 10, learned: 5, blocked: 0, now },
  { state: "running", messages: 1, totalMessages: 4, learned: 0, blocked: 2, now },
  { state: "running", messages: 1, totalMessages: 4, learned: 1, blocked: 0, now },
  { state: "done", messages: 10, totalMessages: 10, learned: 7, blocked: 0, now },
  { state: "done", messages: 3, totalMessages: 10, learned: 1, blocked: 0, now },
  { state: "cancelled", messages: 4, totalMessages: 10, learned: 2, blocked: 0, now },
  { state: "failed", messages: 4, totalMessages: 10, learned: 2, blocked: 0, now },
  { state: "running", messages: 0, totalMessages: 500, learned: 0, blocked: 0, updatedAt: now - 90_000, now },
  { state: "running", messages: 3, totalMessages: 500, learned: 1, blocked: 0, updatedAt: now - 89_999, now },
  { state: "running", messages: 2, totalMessages: 10, learned: 1, blocked: 0, updatedAt: now, cancelRequestedAt: now, now },
  { state: "running", messages: 2, totalMessages: 10, learned: 1, blocked: 3, updatedAt: now - 200_000, cancelRequestedAt: now, now },
  { state: "running", messages: 0, totalMessages: 5, learned: 0, blocked: 0, now },
  { state: "running", messages: 0, totalMessages: 0, learned: 0, blocked: 0, now },
  { state: "running", messages: 12, totalMessages: 10, learned: 0, blocked: 0, now },
  { state: "running", messages: 1, totalMessages: 8, learned: 0, blocked: 0, now },
  { state: "running", messages: 1, totalMessages: 200, learned: 0, blocked: 0, updatedAt: now - 92_500, now },
  { state: "running", messages: 1, totalMessages: 200, learned: 0, blocked: 0, updatedAt: 0, cancelRequestedAt: 0, now },
];
table(
  "const IMPORT: &[Imp]",
  imps.map((v) => {
    const r = formatImportLine(v);
    return `Imp { state: ${rs(v.state)}, m: ${v.messages}, t: ${v.totalMessages}, l: ${v.learned}, b: ${v.blocked}, updated: ${optf(v.updatedAt)}, cancel: ${optf(v.cancelRequestedAt)}, now: ${f(v.now!)}, pct: ${r.pct}, line: ${rs(r.line)}, done: ${b(r.done)}, stalled: ${b(r.stalled)} }`;
  }),
);

const dataPath = join(crate, "tests/skills_plugins_restore_market_golden/data.rs");
mkdirSync(dirname(dataPath), { recursive: true });
writeFileSync(dataPath, `${HEADER}\n// Generated by native/fixtures/lucid-ui/skills_plugins/restore_market/gen.ts. Do not edit.\n\n${out.join("\n")}`);
execFileSync("rustfmt", ["--edition", "2024", dataPath], { stdio: "inherit" });
