// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for the `skills` routes: generated skill folders, answered by the TypeScript modules with
// omp's real discovery and the real scanner. tests/skill_routes_diff.rs replays every call on the Rust routes.
//
// From the repo root, after `bun install`:
//   bun native/crates/lucid-skills/diff/gen_skill_routes.ts [folders] [out.json]
// Defaults: 100 folders into tests/fixtures/skill_routes.json.
//
// Each case is one a fresh install reaches: inputs where the Rust routes answer differently on purpose are
// covered by the Rust tests instead.

import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { discoverSkills } from "@oh-my-pi/pi-coding-agent";
import { validateUserCommand } from "../../../../harness/commands/spec.ts";
import { DEFAULT_POLICY, scanAndDecide } from "../../../../harness/security/gate.ts";
import { ScannerClient } from "../../../../harness/security/scanner_client.ts";
import * as shopping from "../../../../desktop/shopping_skills.ts";
import * as publish from "../../../../desktop/skill_publish.ts";
import * as data from "../../../../desktop/skills_data.ts";
import { importSkill, stopSkillScanner } from "../../../../desktop/skills_import.ts";
import * as registry from "../../../../desktop/skills_registry.ts";
import * as commands from "../../../../desktop/user_commands.ts";

const REPO = resolve(import.meta.dir, "../../../..");
const PER_WORKSPACE = 50;

type Content = string | [string, number];
interface Spec { files: [string, Content][] }

const text = (c: Content): string => (typeof c === "string" ? c : c[0].repeat(c[1]));
const sha = (s: string): string => createHash("sha256").update(s, "utf8").digest("hex");

function random(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const BODIES: Content[] = [
  "Write the notes.\n", "Triage: one hypothesis at a time.\n\n- pull signals\n", "Unicode é ß 🦀 and a tab\t.\n",
  "hidden\u200bzero width\n", "bidi \u202eoverride\n", "cyrillic \u0430dmin\n", "tags \u{e0041}\u{e0042}\n",
  "",
];
/** Past the 20,000 units inspect shows; rare, to keep the fixture small. */
const LONG: Content[] = [["long line of text ", 1200], ["🦀", 10_500]];

/** The skill folders of one workspace. */
function folders(w: number, count: number, rnd: () => number): Spec {
  const pick = <T>(list: readonly T[]): T => list[Math.floor(rnd() * list.length)]!;
  const files: Spec["files"] = [];
  const places = ["ws/.omp/skills", "ws/.omp/skills", "home/.omp/agent/skills", "home/.agents/skills", "ws/.claude/skills"];
  for (let i = 0; i < count; i++) {
    const place = pick(places);
    const name = `s${w}-${i}-${pick(["notes", "triage", "report", "deploy"])}`;
    const dir = `${place}/${name}`;
    const description = pick(["Does one thing well when asked to.", "Short", "Quoted: \"x\" and é", "Use when the build is red."]);
    const body = i % 40 === 7 ? pick(LONG) : pick(BODIES);
    const head = `---\nname: ${name}\ndescription: ${JSON.stringify(description)}\n${rnd() < 0.05 ? "hide: true\n" : ""}---\n`;
    files.push([`${dir}/SKILL.md`, head + text(body)]);
    for (const sub of ["scripts", "references", "assets", "other"]) {
      if (rnd() < 0.2) for (let n = 0; n < 1 + Math.floor(rnd() * 3); n++) files.push([`${dir}/${sub}/f${n}.txt`, "x"]);
    }
    if (place === "ws/.omp/skills" && rnd() < 0.4) {
      const marker = pick([
        JSON.stringify({ registryRef: "oci://registry/x:1", version: "1.0.0", keyId: "pub", installedAt: "2026-01-01T00:00:00.000Z" }),
        JSON.stringify({ registryRef: "", version: "", keyId: 7 }),
        JSON.stringify({ version: "2" }),
        "not json",
        "null",
      ]);
      files.push([`${dir}/.lucid-registry.json`, marker]);
    }
    if (place === "home/.agents/skills" && rnd() < 0.3) files.push([`${place}/SOURCES.md`, `| skill | source |\n| \`${name}\` | vendored 1.0 |  \n`]);
  }
  return { files };
}

function materialize(base: string, spec: Spec): void {
  for (const [rel, content] of spec.files) {
    mkdirSync(join(base, dirname(rel)), { recursive: true });
    writeFileSync(join(base, rel), text(content));
  }
}

function tree(dir: string): Record<string, string> {
  const out: Record<string, string> = {};
  const walk = (at: string) => {
    for (const e of readdirSync(at, { withFileTypes: true })) {
      const p = join(at, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.name !== ".lucid-registry.json") out[relative(dir, p).replaceAll("\\", "/")] = sha(readFileSync(p, "utf8"));
    }
  };
  try { walk(dir); } catch { /* not installed */ }
  return out;
}

// ── one workspace, in a process of its own, spawned with its HOME: omp and the modules read it at import ──
async function child(w: number, count: number, out: string): Promise<void> {
  const base = process.env.LUCID_DIFF_BASE!;
  const ws = join(base, "ws"), home = join(base, "home");
  const rnd = random(1000 + w);
  const pick = <T>(list: readonly T[]): T => list[Math.floor(rnd() * list.length)]!;
  const spec = folders(w, count, rnd);
  materialize(base, spec);
  mkdirSync(join(ws, ".git"), { recursive: true });

  const scanner = new ScannerClient();
  scanner.start();
  const gate: Record<string, { block: boolean; reason: string; trust: string; findings: number }> = {};
  const decide = async (content: string) => {
    const d = await scanAndDecide(scanner, content, DEFAULT_POLICY);
    if (d.failClosed) throw new Error(`the scanner failed: ${d.reason}`);
    gate[sha(content)] = { block: d.block, reason: d.reason, trust: d.trustLabel, findings: d.findings.length };
    return d;
  };

  // `discoverRaw` of skills_data.ts, which is not exported.
  const discover = async () => {
    const enabled = await shopping.shoppingSkillSettings(ws);
    const roots = shopping.BUILTIN_SKILLS.map(shopping.builtinSkillRoot);
    const management = { ...enabled, customDirectories: [...(enabled.customDirectories ?? []).filter((p) => !roots.includes(p)), ...roots] };
    const runtime = await discoverSkills(ws, undefined, enabled);
    const directory = await discoverSkills(ws, undefined, management);
    const native = new Map(runtime.skills.map((s) => [resolve(s.filePath), s.name]));
    return directory.skills.filter((s) => s && !s.hide && s.name).map((s) => {
      const n = native.get(resolve(s.filePath));
      return { name: s.name, description: String(s.description ?? ""), source: String(s.source ?? ""), filePath: s.filePath, baseDir: s.baseDir, ...(n ? { nativeInvocation: `/skill:${n}` } : {}) };
    });
  };

  const calls: { route: string; body: unknown; data: unknown; files?: Record<string, string> }[] = [];
  const call = (route: string, body: unknown, answer: unknown, files?: Record<string, string>) => {
    calls.push({ route, body, data: JSON.parse(JSON.stringify(answer)), ...(files ? { files } : {}) });
  };

  // built-in switches
  const overrides = Object.fromEntries(shopping.BUILTIN_SKILLS.filter(() => rnd() < 0.3).map((n) => [`builtin:${n}`, false]));
  call("set", { overrides }, { changed: shopping.setBuiltinSkillOverrides(overrides) });

  const first = await discover();
  call("list", null, await data.listSkills(ws));
  for (const s of first) {
    const insp = await data.inspectSkill(s.name, ws);
    // The cap can cut a surrogate pair in half, which a Rust string cannot hold: this port drops the half.
    call("inspect", { name: s.name }, { ...insp, ...(insp.body ? { body: insp.body.replace(/[\ud800-\udbff]$/, "") } : {}) });
  }
  call("inspect", { name: "no-such-skill" }, await data.inspectSkill("no-such-skill", ws));
  for (const [i, s] of first.entries()) {
    if (i % 3 === 0) call("rescan", { name: s.name }, await data.rescanSkill(s.name, ws, decide, () => {}));
  }
  call("list", null, await data.listSkills(ws));

  // publish: the whole body is what inspect shows only up to its cap, so publish the short ones
  const root = join(base, "registry");
  let published = 0;
  for (const s of first) {
    if (published === 8) break;
    const insp = await data.inspectSkill(s.name, ws);
    if (!insp.body || insp.body.length >= 20_000) continue;
    published++;
    const version = pick(["", "2.0.0", "not ok"]);
    const targets = pick([undefined, ["local"], ["cloud", "local"]]);
    const dispatcher = new publish.PublishDispatcher();
    dispatcher.setPublishers(publish.publishersFor({ localRoot: root }));
    const receipts = await dispatcher.publish(publish.buildSkillArtifact({ name: insp.name, version: version || "1.0.0", content: insp.body }), targets);
    call("publish", { name: s.name, ...(version ? { version } : {}), ...(targets ? { targets } : {}) }, { ok: receipts.some((r) => r.ok), receipts });
  }

  for (const [i, s] of first.entries()) {
    if (i % 4 === 1) call("remove", { name: s.name }, await data.removeSkill(s.name, ws));
  }
  const second = await discover();
  call("list", null, await data.listSkills(ws));

  // imports
  for (let i = 0; i < 4; i++) {
    const files = [0, 1, 2].map((n) => {
      const body = text(pick(BODIES));
      const name = pick([`Imported ${w}-${i}-${n}.MD`, `drop_${w}_${i}_${n}.md`, `..//${w} ${i} ${n}`]);
      const front = pick(["", `---\nname: Named ${w} ${i} ${n}\n---\n`, `---\nname:  'q-${w}-${i}-${n}'  \r\ndescription: d\n---\n`, `---\ndescription: no name\n---\n`]);
      return { name, content: rnd() < 0.1 ? " \n " : front + body };
    });
    const results = [];
    for (const f of files) {
      if (!f.content.trim()) { results.push({ ok: false, name: f.name, reason: "empty file" }); continue; }
      await decide(f.content);
      results.push(await importSkill(f.name, f.content, ws));
    }
    call("import", { files }, { results });
  }

  // user commands
  for (let i = 0; i < 10; i++) {
    const command = {
      name: rnd() < 0.7 ? pick([`c${w}-${i}`, `/C${w}-${i}`]) : pick(["goal", "Bad Name", "licensing", `long-${"x".repeat(40)}`]),
      body: rnd() < 0.7 ? pick(["Review $ARGS", "plain", "é 🦀 $1"]) : pick(["", "  ", "token ghp_abcdefghijklmnopqrstuv", "password = hunter2secret", "hidden\u200bword", "b".repeat(8001)]),
      ...(rnd() < 0.8 ? pick([{}, { description: " d " }]) : pick([{ description: null }, { description: "d".repeat(201) }])),
      ...(rnd() < 0.85 ? pick([{}, { mode: "skill" }, { mode: null }]) : { mode: "other" }),
      ...(rnd() < 0.85 ? pick([{}, { spec_version: 1 }]) : { spec_version: 2 }),
      created_at: 1000 + i,
      updated_at: 1000 + ((i * 7) % 11) + w / 100,
    };
    const valid = validateUserCommand(command);
    if (valid.ok) await decide(`${valid.command!.name}\n${valid.command!.description}\n${valid.command!.body}`);
    call("command_create", { command }, await commands.createUserCommand(command, ws));
  }
  call("command_delete", { name: `c${w}-0` }, { deleted: commands.deleteUserCommand(`c${w}-0`, ws) });
  call("command_delete", { name: "../x" }, { deleted: commands.deleteUserCommand("../x", ws) });
  call("command_list", null, commands.listUserCommands(ws));

  // registry installs: unsigned, wrongly signed, signed over SKILL.md, and with a signed list of files
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const keys = [{ id: "pub", spki: publicKey.export({ type: "spki", format: "der" }).toString("base64") }];
  const signed = (s: string) => sign(null, Buffer.from(s, "utf8"), privateKey).toString("base64");
  const trusted = [{ id: "pub", key: publicKey }];
  for (let i = 0; i < 10; i++) {
    const name = rnd() < 0.9 ? `reg-${w}-${i}` : "Not Kebab";
    const content = rnd() < 0.9 ? `# ${name}\n\n${text(rnd() < 0.8 ? pick(BODIES.slice(0, 3)) : pick(BODIES))}` : "  ";
    const resources = rnd() < 0.5 ? [{ path: "references/a.md", content: text(rnd() < 0.8 ? pick(BODIES.slice(0, 3)) : pick(BODIES)) }, { path: "run.sh", content: "echo hi\n" }] : undefined;
    const version = pick(["1.0.0", undefined]);
    const artifact = {
      name, content, registryRef: "oci://r", ...(version ? { version } : {}), ...(resources ? { resources } : {}),
      signature: pick([signed(content), signed(content), signed(content), "", signed(`${content}x`)]),
      ...(resources ? { manifestSignature: signed(manifestText(name, version, content, resources)) } : {}),
    };
    const result = await registry.installRegistrySkill(artifact, ws, { trusted, decide, record: () => {} });
    call("install", { artifact }, result, result.installed ? tree(join(ws, ".omp", "skills", name)) : undefined);
  }

  // Paths differ between the two runs: name them.
  const places: [string, string][] = [[base, "$BASE"], [REPO, "$REPO"]];
  const named = (v: unknown) => places.reduce((s, [from, to]) => s.replaceAll(JSON.stringify(from).slice(1, -1), to), JSON.stringify(v));
  // The port writes a comma where the reserved-name message has a long dash.
  writeFileSync(out, named({ spec, keys, first, second, calls, gate }).replaceAll(" \u2014 choose another", ", choose another"));
  scanner.stop();
  stopSkillScanner();
  data.stopSkillDirScanner();
  registry.stopRegistryScanner();
  commands.stopCommandScanner();
  process.exit(0);
}

/** The text a signed list of files covers (desktop/fixtures/skill_manifest_v1.json). */
function manifestText(name: string, version: string | undefined, content: string, resources: { path: string; content: string }[]): string {
  const entry = (s: string) => ({ size: Buffer.byteLength(s), sha256: sha(s) });
  const list = resources.map((r) => ({ path: r.path, ...entry(r.content) })).sort((a, b) => (a.path < b.path ? -1 : 1));
  return JSON.stringify({ format: "lucid-skill-manifest-v1", name, version: version ?? "", skill: entry(content), resources: list });
}

async function main(): Promise<void> {
  const count = Number(process.argv[2] ?? 100);
  const out = resolve(process.argv[3] ?? join(import.meta.dir, "../tests/fixtures/skill_routes.json"));
  const workspaces = [];
  for (let w = 0; w * PER_WORKSPACE < count; w++) {
    const base = realpathSync(mkdtempSync(join(tmpdir(), "lucid-skills-diff-")));
    const part = join(base, "case.json");
    const home = join(base, "home");
    mkdirSync(join(home, ".omp"), { recursive: true });
    const run = Bun.spawnSync([process.execPath, import.meta.path], {
      env: {
        PATH: process.env.PATH ?? "", HOME: home, SCANNER_PYTHON: process.env.SCANNER_PYTHON ?? "python3",
        LUCID_GUI_SETTINGS_FILE: join(home, ".omp", "lucid-gui.json"), LUCID_SKILL_SCAN_PATH: join(home, ".omp", "lucid-skill-scans.jsonl"),
        LUCID_DIFF_BASE: base, LUCID_DIFF_W: String(w), LUCID_DIFF_COUNT: String(Math.min(PER_WORKSPACE, count - w * PER_WORKSPACE)), LUCID_DIFF_OUT: part,
      },
      stdout: "inherit", stderr: "inherit",
    });
    if (!run.success) throw new Error(`workspace ${w} failed`);
    workspaces.push(JSON.parse(readFileSync(part, "utf8")));
    rmSync(base, { recursive: true, force: true });
  }
  writeFileSync(out, JSON.stringify({ workspaces }) + "\n");
  console.log(`${count} skill folders, ${workspaces.reduce((n, w) => n + w.calls.length, 0)} calls -> ${out}`);
}

if (process.env.LUCID_DIFF_BASE) await child(Number(process.env.LUCID_DIFF_W), Number(process.env.LUCID_DIFF_COUNT), process.env.LUCID_DIFF_OUT!);
else await main();
