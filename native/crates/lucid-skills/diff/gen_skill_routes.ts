// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for the `skills` routes: generated skill folders, answered by the TypeScript modules with
// omp's real discovery and the real scanner. tests/skill_routes_diff.rs replays every call on the Rust routes.
// The overrides and Skill Studio draft routes are only in desktop/dev.ts, so a booted engine answers those.
//
// From the repo root, after `bun install`:
//   bun native/crates/lucid-skills/diff/gen_skill_routes.ts [folders] [out.json]
// Defaults: 100 folders into tests/fixtures/skill_routes.json.
//
// Each case is one a fresh install reaches: inputs where the Rust routes answer differently on purpose are
// covered by the Rust tests instead, but a draft carries what the port is to save and, where it differs, answer.

import { createHash, generateKeyPairSync, randomBytes, sign } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { discoverSkills } from "@oh-my-pi/pi-coding-agent";
import { validateUserCommand } from "../../../../harness/commands/spec.ts";
import { DEFAULT_POLICY, scanAndDecide } from "../../../../harness/security/gate.ts";
import { ScannerClient } from "../../../../harness/security/scanner_client.ts";
import * as shopping from "../../../../desktop/shopping_skills.ts";
import * as publish from "../../../../desktop/skill_publish.ts";
import { buildSkillMd, type SkillCandidate } from "../../../../desktop/skill_studio.ts";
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

interface EngineCall {
  route: "overrides" | "draft";
  companion?: boolean;
  /** The switches file before the call; null when there is none. */
  stored?: string | null;
  send?: string;
  status: number;
  reply: string;
  /** For a candidate: the SKILL.md the port then has under `slug`, and its answer's data where it differs. */
  port?: { slug: string; file: string | null; data?: object };
}

interface Engine {
  /** The engine's working folder. */
  cwd: string;
  request(method: string, path: string, body?: string): Promise<{ status: number; reply: string }>;
  stop(): Promise<void>;
}

/** desktop/dev.ts, booted in a folder of its own under `base`. */
async function boot(base: string, companion: boolean): Promise<Engine> {
  const cwd = join(base, "engine");
  mkdirSync(cwd, { recursive: true });
  const probe = Bun.serve({ port: 0, fetch: () => new Response() });
  const port = probe.port!;
  probe.stop(true);
  const token = randomBytes(32).toString("hex");
  const log = join(base, "engine.log");
  const server = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], {
    cwd,
    env: { ...process.env, PORT: String(port), LUCID_MAIN_TOKEN: token, LUCID_DATA_ROOT: join(base, "data"), ...(companion ? { LUCID_COMPANION: "1" } : {}) },
    stdout: Bun.file(log), stderr: Bun.file(log),
  });
  const request = async (method: string, path: string, body?: string) => {
    const r = await fetch(`http://127.0.0.1:${port}${path}`, { method, body, headers: { "x-lucid-token": token, "content-type": "application/json" } });
    return { status: r.status, reply: await r.text() };
  };
  const stop = async () => { server.kill(); await server.exited; };
  const deadline = Date.now() + 60_000;
  while (Date.now() < deadline && server.exitCode === null) {
    try { if ((await request("GET", "/api/health")).status === 200) return { cwd, request, stop }; } catch { /* not listening yet */ }
    await Bun.sleep(100); // a booting server: no event to await
  }
  await stop();
  throw new Error(`the engine did not boot:\n${readFileSync(log, "utf8").slice(-2000)}`);
}

interface Draft {
  send: string;
  /** Why the port refuses what the original saves. */
  refused?: "exists" | "invalid";
}

interface Held {
  name: string;
  /** The SKILL.md in the workspace's folder of that name, hashed. */
  file: string | null;
}

/** The draft bodies sent: what the route refuses, what buildSkillMd reshapes, and what the gate blocks. */
function drafts(w: number, held: Held | undefined): Draft[] {
  const c = (name: string, description: string, body: string) => ({ candidate: { name, description, body } });
  const again = JSON.stringify(c(`draft-${w}-notes`, "again", "second"));
  const lines = JSON.stringify(c(`draft-${w}-lines\nand more`, "two lines", "body"));
  const bodies: unknown[] = [
    c(`draft-${w}-notes`, '  Does\tone\n thing "well" \\ always \u00a0\u2028\ufeff', "# Steps\n\n1. do it\n\n"),
    c(`draft-${w}-front`, "its own frontmatter", "---\nname: other\ndescription: x\n---\n\nBody é 🦀\n---\nmore\n"),
    c(`draft-${w}-crlf`, "crlf", "---\r\nname: other\r\n---\r\n  \r\nBody\r\n"),
    c(`draft-${w}-open`, "u\u0085x", "---\n---\nnot closed\u0085"),
    c(`Draft ${w} "Odd"_Name!`, "", ""),
    c("", `draft-${w} nameless`, "body"),
    c(`../../draft-${w}-up/..`, "a path", "body"),
    c(`draft-${w}-long-${"a".repeat(46)}-tail`, "long", "body"),
    c(`draft-${w}-hash #x`, "a comment to YAML", "body"),
    c(`00${w}`, "a number to YAML", "body"),
    c(`draft-${w}-hidden`, "hidden", "zero\u200bwidth\n"),
    c(`draft-${w}-bidi`, "bi\u202edi", "body"),
    {}, { candidate: null }, { candidate: "draft" }, { candidate: [] }, { candidate: { name: "a", description: "b" } },
    { candidate: { name: 1, description: "b", body: "c" } }, [], 5, null,
  ];
  return [
    ...[...bodies.map((b) => JSON.stringify(b)), "not json", ""].map((send) => ({ send })),
    { send: again, refused: "exists" },
    { send: lines, refused: "invalid" },
    ...(held ? [{ send: JSON.stringify(c(held.name, "the name of another skill", "body")), refused: "exists" as const }] : []),
  ];
}

/** The calls only dev.ts answers. */
async function engineCalls(base: string, w: number, rnd: () => number, decide: (content: string) => Promise<unknown>, held: Held | undefined): Promise<EngineCall[]> {
  const calls: EngineCall[] = [];
  const switches = join(base, "home", ".omp", "lucid-skill-enabled.json");
  const some = () => JSON.stringify(Object.fromEntries(shopping.BUILTIN_SKILLS.filter(() => rnd() < 0.7).map((n) => [`builtin:${n}`, rnd() < 0.3]).reverse()));
  const overrides = async (engine: Engine, companion: boolean, stored: string | null, method = "GET") => {
    if (stored === null) rmSync(switches, { force: true });
    else writeFileSync(switches, stored);
    calls.push({ route: "overrides", companion, stored, ...(await engine.request(method, "/api/skills/overrides")) });
  };

  const engine = await boot(base, true);
  try {
    for (const stored of [null, some(), some(), some(), '{"other":1}', "{", "[]", '{"builtin:lucid-sketch":"no"}']) await overrides(engine, true, stored);
    await overrides(engine, true, some(), "POST");
    const saved = new Map<string, string>();
    if (held?.file) saved.set(held.name, held.file);
    for (const { send, refused } of drafts(w, held)) {
      let candidate: SkillCandidate | undefined;
      try { candidate = JSON.parse(send)?.candidate; } catch { /* the engine answers it */ }
      if (candidate && ![candidate.name, candidate.description, candidate.body].every((f) => typeof f === "string")) candidate = undefined;
      if (candidate) await decide(buildSkillMd(candidate));
      const answer = await engine.request("POST", "/api/skill-studio/draft", send);
      let port: EngineCall["port"];
      if (candidate) {
        const data = JSON.parse(answer.reply).data as { ok: boolean; name: string; path?: string };
        // The port writes the slug as the name. The original takes a nameless draft's from the next line.
        const slug = candidate.name === "" ? "skill" : data.name;
        const content = buildSkillMd({ ...candidate, name: slug });
        await decide(content);
        if (refused) {
          if (!data.ok) throw new Error(`the original refuses ${send} too`);
          const reason = refused === "exists" ? `a skill named "${slug}" already exists; remove it or rename the draft` : "invalid candidate";
          port = { slug, file: saved.get(slug) ?? null, data: { ok: false, name: refused === "exists" ? slug : "", reason } };
        } else if (!data.ok) port = { slug, file: null };
        else {
          // The original imports into the engine's own folder; a name that is its slug gives the same bytes.
          const written = Object.entries(tree(engine.cwd)).filter(([path]) => path.endsWith(`/${data.name}/SKILL.md`));
          if (written.length !== 1) throw new Error(`draft ${data.name}: ${written.length} files written`);
          if (candidate.name === slug && written[0]![1] !== sha(content)) throw new Error(`draft ${slug}: not the original's bytes`);
          saved.set(slug, sha(content));
          port = { slug, file: sha(content), ...(slug === data.name ? {} : { data: { ...data, name: slug, path: `.omp/skills/${slug}/SKILL.md` } }) };
        }
      }
      calls.push({ route: "draft", send, ...answer, ...(port ? { port } : {}) });
    }
  } finally {
    await engine.stop();
  }

  if (w === 0) {
    const alone = await boot(base, false);
    try { await overrides(alone, false, null); } finally { await alone.stop(); }
  }
  return calls;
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
  // A skill omp does not have: publishing says what inspecting it says, as dev.ts answers.
  const gone = await data.inspectSkill("no-such-skill", ws);
  call("publish", { name: "no-such-skill" }, { ok: false, receipts: [], reason: gone.reason ?? "skill not found or empty" });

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
  // A credential keyword as the short value of the one before it. No random choice: the other cases stay.
  for (const [i, body] of (w === 0 ? ["api_key: secret: value12value12", "secret: pass: value12value12", 'secret=pass="value12value12"'] : []).entries()) {
    const command = { name: `leak-${i}`, body };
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

  // A skill from outside the workspace's own folders, for a draft of its name.
  const other = second.find((s) => !s.filePath.startsWith(join(ws, ".omp")) && /^[a-z0-9]+(-[a-z0-9]+)*$/.test(s.name));
  const engine = await engineCalls(base, w, rnd, decide, other && { name: other.name, file: null });

  // Paths differ between the two runs: name them.
  const places: [string, string][] = [[base, "$BASE"], [REPO, "$REPO"]];
  const named = (v: unknown) => places.reduce((s, [from, to]) => s.replaceAll(JSON.stringify(from).slice(1, -1), to), JSON.stringify(v));
  // The port writes a comma where the reserved-name message has a long dash.
  writeFileSync(out, named({ spec, keys, first, second, calls, engine, gate }).replaceAll(" \u2014 choose another", ", choose another"));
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
  console.log(`${count} skill folders, ${workspaces.reduce((n, w) => n + w.calls.length + w.engine.length, 0)} calls -> ${out}`);
}

if (process.env.LUCID_DIFF_BASE) await child(Number(process.env.LUCID_DIFF_W), Number(process.env.LUCID_DIFF_COUNT), process.env.LUCID_DIFF_OUT!);
else await main();
