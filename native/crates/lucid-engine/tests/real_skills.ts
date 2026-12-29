// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "skills" with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): every route of the group through the public port, one writer of its files, what the engine still
// does with them (an agent start reads the switches, the agent drafts a command), and the way to the TypeScript engine
// and back. Home, data root and workspace are temporary folders and the agent is the house fake one. Run by hand like
// real_engine.ts, with python3 for the scanner:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_skills.ts BINARY'

import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { check, lucid, until, type Door } from "./real_common.ts";

const DRAFTED = { name: "retro", description: "d", body: "Look back.", mode: "send" };
const SWITCH_OFF = { "builtin:lucid-sketch": false };
/** The agent follows these steps, and every one of its processes writes its arguments to `trace`. */
const L = await lucid((root) => {
  const steps = join(root, "steps.json");
  const drafts = { sessionUpdate: "tool_call", toolCallId: "call-1", title: "slash_command_create", kind: "other", status: "pending", rawInput: { commandJson: JSON.stringify(DRAFTED) } };
  writeFileSync(steps, JSON.stringify({ chat: true, prompts: { hello: [{ chunk: "hi" }], "draft a command": [{ update: drafts }, { chunk: "drafted" }] } }));
  return `Object.assign(process.env, ${JSON.stringify({ FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: steps, FAKE_ACP_TRACE: join(root, "trace") })});`;
});
const { root, data, home, ws, ask, reply } = L;

const put = (file: string, text: string): void => {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, text);
};
const skill = (name: string): string => `---\nname: ${name}\ndescription: the ${name} skill\n---\n\nDo the ${name} thing.\n`;
const skills = join(ws, ".omp", "skills");
const commands = join(ws, ".omp", "commands");
const switches = join(data, "lucid-skill-enabled.json");
const ledger = join(home, ".omp", "lucid-skill-scans.jsonl");
const published = join(home, ".omp", "skill-registry", "seed", "1.0.0", "SKILL.md");
const events = join(home, ".omp", "lucid-events.ndjson");

/** Every file of the group that is there, with what and when it was written. */
const state = (): string => {
  const files: string[] = [switches, ledger, published];
  for (const folder of [skills, commands]) {
    if (existsSync(folder)) files.push(...readdirSync(folder, { recursive: true, encoding: "utf8" }).map((f) => join(folder, f)));
  }
  return JSON.stringify(files.sort().flatMap((f) => {
    if (!existsSync(f) || statSync(f).isDirectory()) return [];
    const s = statSync(f);
    return [[f, s.ino, s.mtimeMs, readFileSync(f, "utf8")]];
  }));
};

interface Row { name: string; root: string; trust: string; scanAgain?: boolean }
interface Imported { results: { ok: boolean; blocked?: boolean }[] }
interface Command { name: string }
interface Security { live: { quarantined: { tool: string }[] } }

interface Traced { side: boolean; start?: { args: string[] } }
/** The arguments of each start of the chat's agent. */
const starts = (): string[][] => readFileSync(join(root, "trace"), "utf8").split("\n").filter(Boolean).flatMap((line) => {
  const traced: Traced = JSON.parse(line); // a line the fake agent wrote
  return traced.start && !traced.side ? [traced.start.args] : [];
});
/** The skill folders the last started agent was given, from the overlay in its arguments. */
const given = (): string[] => {
  const overlay = starts().at(-1)!.find((a) => a.includes("lucid-shopping-"))!;
  const written: { skills: { customDirectories: string[] } } = JSON.parse(readFileSync(overlay.slice(overlay.indexOf(data)), "utf8")); // the engine wrote it
  return written.skills.customDirectories;
};
const turn = async (text: string): Promise<string> => {
  const answer = await (await ask("POST", "/api/chat", { text })).text();
  check(`a turn: ${text}`, answer.includes('"done"'), answer);
  return answer;
};
const has = (folders: string[], name: string): boolean => folders.some((d) => d.endsWith(`/${name}`));
const listed = async (): Promise<{ by: string; names: string[]; rows: Row[] }> => {
  const { by, data: rows } = await reply<Row[]>("/api/skills");
  return { by, names: rows.map((r) => r.name), rows };
};
const commandNames = async (): Promise<{ by: string; names: string[] }> => {
  const { by, data: rows } = await reply<Command[]>("/api/usercommand");
  return { by, names: rows.map((c) => c.name) };
};

put(join(skills, "seed", "SKILL.md"), skill("seed"));
put(join(home, ".omp", "agent", "skills", "mine", "SKILL.md"), skill("mine"));

await L.run(async () => {
  let door: Door = await L.start();
  await turn("hello");
  check("the agent is given the built-in skill", has(given(), "lucid-sketch"), given());

  console.log("\nevery route of the group, through the public port");
  const first = await listed();
  check("GET /api/skills: the front door's own, with what omp finds", first.by === "rust" && ["seed", "mine", "lucid-sketch"].every((n) => first.names.includes(n)), first.names);
  const overrides = await ask("GET", "/api/skills/overrides");
  check("/api/skills/overrides: no route without a companion window", overrides.status === 404 && !overrides.headers.has("date"), overrides.status);
  const before = starts().length;
  const set = await reply<{ changed: boolean }>("/api/skills", "POST", { overrides: SWITCH_OFF });
  check("POST /api/skills: the front door's own, and stored", set.by === "rust" && set.data.changed && readFileSync(switches, "utf8") === `${JSON.stringify(SWITCH_OFF)}\n`, set);
  const stored = state();

  const imported = await reply<Imported>("/api/skills/import", "POST", { files: [{ name: "added.md", content: skill("added") }, { name: "bad.md", content: "# hidden\u200Btext\n" }] });
  check("POST /api/skills/import: the clean file written, the other held", imported.by === "rust" && imported.data.results[0]?.ok && imported.data.results[1]?.blocked && existsSync(join(skills, "added", "SKILL.md")) && !existsSync(join(skills, "bad")), imported);
  const inspected = await reply<{ ok: boolean; body: string }>("/api/skills/inspect", "POST", { name: "seed" });
  check("POST /api/skills/inspect", inspected.by === "rust" && inspected.data.body.includes("Do the seed thing."), inspected);
  const rescanned = await reply<{ trust: string }>("/api/skills/rescan", "POST", { name: "seed" });
  check("POST /api/skills/rescan: in the ledger", rescanned.by === "rust" && rescanned.data.trust === "trusted" && readFileSync(ledger, "utf8").includes(":seed"), rescanned);
  const install = await reply<{ installed: boolean; stage: string }>("/api/skills/registry/install", "POST", { artifact: { name: "notes", version: "1.0.0", content: skill("notes"), signature: "bm8=" } });
  check("POST /api/skills/registry/install: refused without a trusted key", install.by === "rust" && !install.data.installed && install.data.stage === "signature", install);
  const publish = await reply<{ ok: boolean }>("/api/skills/publish", "POST", { name: "seed" });
  check("POST /api/skills/publish: in the local registry", publish.by === "rust" && publish.data.ok && existsSync(published), publish);
  const draft = await reply<{ ok: boolean }>("/api/skill-studio/draft", "POST", { candidate: { name: "Daily Standup", description: "d", body: "Summarize." } });
  check("POST /api/skill-studio/draft: a skill of the workspace", draft.by === "rust" && draft.data.ok && existsSync(join(skills, "daily-standup", "SKILL.md")), draft);
  const removed = await reply<{ ok: boolean }>("/api/skills/remove", "POST", { name: "mine" });
  check("POST /api/skills/remove: the user's skill is gone", removed.by === "rust" && removed.data.ok && !existsSync(join(home, ".omp", "agent", "skills", "mine")), removed);

  console.log("\nthe agent drafts a command, and the window saves it");
  const answer = await turn("draft a command");
  check("the engine hands the draft to the window and writes no command", answer.includes('"slash-command-created"') && !existsSync(commands), answer);
  const created = await reply<{ ok: boolean }>("/api/usercommand", "POST", { command: DRAFTED });
  check("POST /api/usercommand", created.by === "rust" && created.data.ok && existsSync(join(commands, "retro.json")), created);
  await until("its event", async () => readFileSync(events, "utf8").split("\n").some((l) => l.includes("command_created") && l.includes("retro")));
  check("and the engine has its event", true);
  const own = await commandNames();
  check("GET /api/usercommand", own.by === "rust" && own.names.includes("retro"), own);
  const deleted = await reply<{ deleted: boolean }>("/api/usercommand/delete", "POST", { name: "retro" });
  check("POST /api/usercommand/delete", deleted.by === "rust" && deleted.data.deleted && !existsSync(join(commands, "retro.json")), deleted);
  await reply("/api/usercommand", "POST", { command: { ...DRAFTED, name: "keep" } });

  console.log("\nwhat the engine still does, and one writer");
  const security = await reply<Security>("/api/security");
  const held = security.data.live.quarantined.map((b) => b.tool);
  check("the Security panel has the front door's refusals", security.by === "typescript" && held.includes("skill_import") && held.includes("skill_registry_install"), held);
  const activated = await reply<{ recorded: boolean }>("/api/skill/activated", "POST", { command: "/seed", name: "seed", source: "project" });
  check("an activation is recorded by the engine", activated.by === "typescript" && readFileSync(events, "utf8").includes("skill_activated"), activated);
  const leftOut = await reply<unknown>("/api/left-out");
  check("/api/left-out answers", leftOut.by === "typescript", leftOut);
  const written = state();
  await turn("hello");
  check("the switch restarted the agent", starts().length > before, [before, starts().length]);
  check("and the new one is not given the skill that was turned off", !has(given(), "lucid-sketch") && has(given(), "comparison-report"), given());
  check("the engine read the switches and wrote no file of the group", state() === written && readFileSync(switches, "utf8") === `${JSON.stringify(SWITCH_OFF)}\n` && stored.includes("lucid-sketch"));
  check("and no lock lies in the workspace", !existsSync(join(ws, ".omp", "locks")) && readdirSync(join(home, ".omp", "locks")).some((f) => f.startsWith("skills-write-")));
  for (const path of ["/api/skills", "/api/usercommand"]) {
    const direct = await L.direct(path);
    check(`the engine itself refuses ${path}`, direct.status === 409 && (await direct.text()).includes('"not_owner"'));
  }

  console.log("\nthe way to the TypeScript engine");
  await L.give(door, { skills: "typescript" });
  const back = await until("the engine to answer", async () => { const l = await listed(); return l.by === "typescript" ? l : null; });
  check("it reads the skills and the verdict the front door wrote", ["added", "daily-standup", "seed"].every((n) => back.names.includes(n)) && back.rows.find((r) => r.name === "seed")?.trust === "trusted", back.rows);
  const theirSwitch = await reply<{ changed: boolean }>("/api/skills", "POST", { overrides: SWITCH_OFF });
  check("and the switches", theirSwitch.by === "typescript" && !theirSwitch.data.changed, theirSwitch);
  const theirCommands = await commandNames();
  check("and the commands", theirCommands.by === "typescript" && theirCommands.names.includes("keep"), theirCommands);
  const theirs = await reply<{ ok: boolean }>("/api/usercommand", "POST", { command: { ...DRAFTED, name: "theirs" } });
  await reply("/api/skills", "POST", { overrides: {} });
  check("and writes them", theirs.by === "typescript" && theirs.data.ok && existsSync(join(commands, "theirs.json")) && readFileSync(switches, "utf8") === "{}\n", theirs);
  const theirImport = await reply<Imported>("/api/skills/import", "POST", { files: [{ name: "theirs.md", content: skill("theirs") }] });
  const theirScan = await reply<{ trust: string }>("/api/skills/rescan", "POST", { name: "seed" });
  check("and imports and scans", theirImport.by === "typescript" && theirImport.data.results[0]?.ok && theirScan.by === "typescript" && theirScan.data.trust === "trusted", [theirImport, theirScan]);

  console.log("\nand back");
  await L.stop(door);
  door = await L.start();
  const again = await commandNames();
  check("the front door reads what the engine wrote", again.by === "rust" && again.names.includes("theirs") && again.names.includes("keep"), again);
  const same = await reply<{ changed: boolean }>("/api/skills", "POST", { overrides: {} });
  check("and its switches", same.by === "rust" && !same.data.changed, same);
  const after = await listed();
  const seed = after.rows.find((r) => r.name === "seed");
  check("and its skills", after.by === "rust" && after.names.includes("theirs"), after.names);
  check("its verdict names no content, so the skill has to be scanned again", seed?.trust === "untrusted" && seed.scanAgain === true, seed);
  await reply("/api/skills/rescan", "POST", { name: "seed" });
  const scanned = (await listed()).rows.find((r) => r.name === "seed");
  check("and counts after that", scanned?.trust === "trusted" && scanned.scanAgain === undefined, scanned);
  await L.stop(door);
});
