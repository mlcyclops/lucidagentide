// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/plugins_diff.rs: runs the real desktop/plugins and harness/plugins modules on the
// cases Rust wrote to INPUT, and writes what they answered and left on disk to OUTPUT. The database module is
// replaced by nothing (the installer's imports reach it), so no native package is needed. The modules are imported
// dynamically: the stub has to be registered first, and static imports would load before it.

Bun.plugin({ name: "no-duckdb", setup(b) { b.module("@duckdb/node-api", () => ({ exports: { DuckDBInstance: {} }, loader: "object" })); } });

const { createHash, createPublicKey } = await import("node:crypto");
const { mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync, existsSync, lstatSync } = await import("node:fs");
const { dirname, join } = await import("node:path");

const repo = process.env.REPO!;
const pkg = await import(join(repo, "harness/plugins/package.ts"));
const inst = await import(join(repo, "desktop/plugins/install.ts"));
const installed = await import(join(repo, "desktop/plugins/installed.ts"));
const restore = await import(join(repo, "desktop/plugins/restore.ts"));
const auth = await import(join(repo, "desktop/plugins/authenticode.ts"));
const { isScannerUnavailable } = await import(join(repo, "desktop/kb_pack.ts"));
const { PREMIUM_PLUGINS } = await import(join(repo, "desktop/renderer/plugin_catalog.ts"));

type Step = {
  op: string; id: string; pkg?: string; url: string; path: string; dir: string; sha: string; accept: boolean; offered?: string;
  filename: string; expect?: string; keep: boolean; data: string; from: string; to: string;
  scanner?: string; stopFails?: boolean; platform?: string; egress?: unknown; maxDownload?: number;
  response: { error?: string; status: number; file?: string; headers?: Record<string, string> };
};
type Pure = {
  paths: string[]; manifests: string[]; signatures: { manifest: string; sig: string; noKeys?: boolean }[];
  urls: { url: string; loopback?: boolean }[]; scannable: { name: string; data: string }[]; unavailable: string[];
  offered: unknown[]; verdicts: string[]; needs: string[];
};
// Written by the Rust test beside this script, in exactly this shape.
const input = JSON.parse(readFileSync(process.env.INPUT!, "utf8")) as { spki: string; pkgs: string; work: string; pure: Pure; scenarios: { name: string; steps: Step[] }[] };
const trusted = [{ id: "test-publisher", key: createPublicKey({ key: Buffer.from(input.spki, "base64"), type: "spki", format: "der" }) }];
const sha = (b: Buffer | string): string => createHash("sha256").update(b).digest("hex");

const check = (raw: string, requireFiles: boolean) => {
  let parsed: unknown;
  try { parsed = JSON.parse(raw); } catch { return { ok: false, reason: "parse" }; }
  const v = pkg.validatePluginManifest(parsed, { requireFiles });
  return v.ok ? { ok: true, canonical: pkg.canonicalPluginBytes(v.manifest).toString("utf8") } : { ok: false, reason: v.reason };
};

function pure(p: Pure) {
  return {
    paths: p.paths.map((s) => pkg.safeRelPath(s)),
    manifests: p.manifests.map((m) => check(m, true)),
    staged: p.manifests.map((m) => check(m, false)),
    signatures: p.signatures.map((c) => {
      const r = pkg.verifyPluginSignature(JSON.parse(c.manifest), c.sig, c.noKeys ? [] : trusted);
      return { ok: r.ok, reason: r.reason };
    }),
    urls: p.urls.map((u) => {
      if (u.loopback) process.env.LUCID_PLUGIN_DEV_LOOPBACK = "1"; else delete process.env.LUCID_PLUGIN_DEV_LOOPBACK;
      return inst.downloadUrlProblem(u.url);
    }),
    scannable: p.scannable.map((c) => inst.isScannableText(c.name, Buffer.from(c.data, "base64"))),
    unavailable: p.unavailable.map((r) => isScannerUnavailable(r)),
    offered: p.offered.map((raw) => pkg.parseOfferedIndex(raw)),
    verdicts: p.verdicts.map((s) => auth.authenticodeVerdict(s)),
    needs: p.needs.map((s) => auth.needsAuthenticode(s)),
    storeIds: PREMIUM_PLUGINS.filter((x: { sale: string; available?: boolean }) => x.sale === "buy" && x.available).map((x: { id: string }) => x.id),
  };
}

/** Every file under `root`: JSON files as text (the caller normalizes times), others by hash. Folders too. */
function snapshot(root: string): Record<string, string> {
  const out: Record<string, string> = {};
  const walk = (dir: string, rel: string): void => {
    let names: string[];
    try { names = readdirSync(dir); } catch { return; }
    for (const name of names) {
      const abs = join(dir, name);
      const r = rel ? `${rel}/${name}` : name;
      if (r === "log.jsonl") continue;
      if (lstatSync(abs).isDirectory()) { out[`${r}/`] = ""; walk(abs, r); continue; }
      const data = readFileSync(abs);
      out[r] = /(^|\/)(current|plugin-ledger(\.prev)?)\.json$/.test(r) ? data.toString("utf8") : sha(data);
    }
  };
  walk(root, "");
  return out;
}

const results: unknown[] = [];
for (const sc of input.scenarios) {
  const root = join(input.work, sc.name);
  mkdirSync(root, { recursive: true });
  process.env.LUCID_DATA_ROOT = root;
  process.env.LUCID_PLUGIN_LOG_PATH = join(root, "log.jsonl");
  delete process.env.LUCID_PLUGIN_DEV_LOOPBACK;
  const plugins = join(root, "plugins");
  const subst = (s: string): string => s.replaceAll("{pkgs}", input.pkgs);
  let step = {} as Step; // set before each use, in the loop below
  let blocks: unknown[] = [], scans: string[] = [], switched: string[] = [];
  const deps = {
    trusted,
    root: plugins,
    decide: async (t: string) => {
      scans.push(sha(t));
      if (step.scanner === "throws") throw new Error("boom");
      if (t.includes("EVIL-MARK")) return { block: true, reason: "hidden instruction found", trustLabel: "quarantined", findings: [{}], failClosed: false };
      if (step.scanner === "down" || t.includes("DOWN-MARK")) return { block: true, reason: "fail-closed: scan unavailable (scanner not running)", trustLabel: "quarantined", findings: [], failClosed: true };
      return { block: false, reason: "clean", trustLabel: "trusted", findings: [], failClosed: false };
    },
    record: (b: unknown) => { blocks.push(b); },
    beforeSwitch: async (id: string) => { switched.push(id); if (step.stopFails) throw new Error("cannot stop"); },
    authenticode: (p: string) => readFileSync(p, "utf8").includes("BADSIG") ? { ok: false, reason: "Authenticode status is NotSigned" } : { ok: true, reason: "valid" },
    get platform() { return step.platform ?? "linux"; },
    get managedEgress() { return step.egress ?? { allowedHosts: [], deniedHosts: [], disableDangerMode: false, lock: false }; },
    get maxDownloadBytes() { return step.maxDownload; },
    fetchImpl: (async () => {
      const r = step.response;
      if (r.error) throw new Error(r.error);
      if (r.status >= 300 && r.status < 400) throw new Error("unexpected redirect");
      const body = r.file ? readFileSync(join(input.pkgs, r.file)) : null;
      return new Response(body, { status: r.status, headers: r.headers ?? {} });
    }) as unknown as typeof fetch,
  };
  const healer = restore.createPluginHealer(deps, () => {});

  const run = async (): Promise<unknown> => {
    switch (step.op) {
      case "url": return inst.installPluginFromUrl(step.url, step.id, deps);
      case "bytes": return inst.installPluginBytes(readFileSync(join(input.pkgs, step.pkg)), step.id, deps);
      case "inspect": return inst.inspectPluginFile(subst(step.path), deps);
      case "file": return inst.installPluginFile(subst(step.path), { sha256: step.sha, acceptUnsigned: step.accept, offeredId: step.offered ?? undefined }, deps);
      case "offered": return inst.installOfferedPlugin(step.id, subst(step.dir), deps);
      case "world": {
        const bytes = step.pkg ? readFileSync(join(input.pkgs, step.pkg)) : Buffer.alloc(0);
        return inst.installWorldBytes(bytes, step.filename, deps, step.expect ?? null);
      }
      case "uninstall": return inst.uninstallPlugin(step.id, step.keep, plugins);
      case "license": return inst.readPluginLicense(step.id);
      case "export": { const r = inst.exportWorld(step.id, plugins); return r.ok ? { ok: true, name: r.name, sha: sha(r.bytes) } : r; }
      case "asset": return installed.resolveWorldAsset(step.path, plugins);
      case "worlds": return installed.listInstalledWorlds(plugins);
      case "list": return installed.listInstalled(plugins).map((p: { manifest: { id: string; version: string }; signed: boolean; keyId?: string; source: string; installedAt: string }) => ({ id: p.manifest.id, version: p.manifest.version, signed: p.signed, keyId: p.keyId ?? null, source: p.source, at: p.installedAt }));
      case "health": return healer.health();
      case "restore": return healer.restore(step.id ?? undefined);
      case "startup": return healer.startup();
      case "write": { const p = join(root, step.path); mkdirSync(dirname(p), { recursive: true }); writeFileSync(p, Buffer.from(step.data, "base64")); return null; }
      case "remove": rmSync(join(root, step.path), { recursive: true, force: true }); return null;
      case "rename": if (existsSync(join(root, step.from))) renameSync(join(root, step.from), join(root, step.to)); return null;
      default: throw new Error(`unknown op ${step.op}`);
    }
  };

  let logged = 0;
  const out: unknown[] = [];
  for (const s of sc.steps) {
    step = s;
    blocks = []; scans = []; switched = [];
    let result: unknown;
    try { result = await run(); } catch (e) { result = { threw: (e as Error).message }; }
    let lines: string[] = [];
    try { lines = readFileSync(join(root, "log.jsonl"), "utf8").split("\n").filter(Boolean); } catch { /* nothing logged yet */ }
    const log = lines.slice(logged);
    logged = lines.length;
    out.push({ result: result === undefined ? null : result, blocks, scans, switched, log, tree: snapshot(root) });
  }
  results.push({ name: sc.name, steps: out });
}

writeFileSync(process.env.OUTPUT!, JSON.stringify({ pure: pure(input.pure), scenarios: results }));
process.exit(0);
