// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Run by desktop/engine_owners.test.ts with a home of its own (never the user's): calls a writer of each group's files, with the groups
// named in argv given to the Rust engine, and prints what became of each call.

import { join } from "node:path";
import { homedir } from "node:os";
import { generateKeyPairSync, randomBytes, sign } from "node:crypto";
import { saveCommandFile, deleteCommandFile } from "../../harness/commands/file_store.ts";
import { KgRegistry } from "../../harness/kb/registry.ts";
import { KbGraphStore } from "../../harness/kb/store.ts";
import { KnowledgeStore } from "../../harness/knowledge/store.ts";
import { upsertRemoteAgent } from "../../harness/mcp/registry.ts";
import { PersonalStore } from "../../harness/personal/store.ts";
import { createProtectors, writeProtectors } from "../../harness/personal/protectors.ts";
import { TrainerStore } from "../../harness/trainer/store.ts";
import { setUsageLedgerStore, usageLedger, codeActivity, setCodeActivityStore } from "../../tools/memory_data.ts";
import { saveChatBg } from "../chat_bg.ts";
import { parseTable, readOwnerTable, takeOwners } from "../engine_owners.ts";
import { _setVaultBackendForTest } from "../engine_vault.ts";
import type { IncidentInput } from "../incident_report.ts";
import { markIncidentSeen, recordIncident, updateIncident } from "../incident_store.ts";
import { logPackAttempt } from "../kb_pack.ts";
import { storeAsset, removeAsset, saveChatUpload } from "../kgw_assets.ts";
import { destroyCui, setupCui, setupPersonal, unlockCui, unlockPersonal, unlockPersonalWithKey } from "../personal.ts";
import { archiveBrief, deleteBrief, restoreBrief, saveBrief } from "../report_store.ts";
import { recordBlock } from "../security_log.ts";
import { BUILTIN_SKILLS, setBuiltinSkillOverrides } from "../shopping_skills.ts";
import { LocalRegistryPublisher } from "../skill_publish.ts";
import { removeSkill } from "../skills_data.ts";
import { importSkill } from "../skills_import.ts";
import { recordSkillActivated } from "../skills_log.ts";
import { installRegistrySkill } from "../skills_registry.ts";
import { recordScanVerdict } from "../skills_scan_log.ts";
import { useDemoPack } from "../trainer_session.ts";
import { ensureGitignored, importEnvFile, materializeEnvFile, reblankMaterializedJournal, unmaterializeAll, unmaterializeEnvFile } from "../vault_env_import.ts";
import { stageWhisperBinary } from "../whisper_binary_stage.ts";
import { stageWhistleAssets } from "../whistle_stage.ts";

let master: Buffer | null = null;
_setVaultBackendForTest(() => ({ kind: "dpapi", read: () => master ?? { missing: "absent" }, create: (key) => { master = Buffer.from(key); return true; } }));

const root = join(import.meta.dir, "..", "..");
const lost = process.argv.slice(2);
const omp = join(homedir(), ".omp");
const ws = process.env.TEST_WORKSPACE!;
if (lost.length) {
  const text = readOwnerTable(root);
  takeOwners(Object.fromEntries(parseTable(text).table!.groups.map((g) => [g.name, lost.includes(g.name) ? "rust" : "typescript"])), text);
}

const png = Buffer.from("89504e470d0a1a0a0000000d49484452", "hex");
const incident: IncidentInput = { kind: "unclean-shutdown", outcome: "recovered", product: "LUCID", version: "0", platform: "test", arch: "test", summary: "test", events: [] };
const calls: Record<string, () => unknown> = {
  "skills: command": () => saveCommandFile(ws, { name: "mine", description: "d", mode: "send", body: "b", spec_version: 1, created_at: 1, updated_at: 1 }),
  "skills: command removed": () => deleteCommandFile(ws, "seeded"),
  "skills: switched off": () => setBuiltinSkillOverrides({ [`builtin:${BUILTIN_SKILLS[0]}`]: false }),
  "skills: import": () => importSkill("a.md", "# a skill\n\nText.", ws),
  "skills: install": () => {
    const { privateKey, publicKey } = generateKeyPairSync("ed25519");
    const content = "# installed";
    return installRegistrySkill({ name: "installed", version: "1.0.0", content, signature: sign(null, Buffer.from(content), privateKey).toString("base64") } as never, ws, {
      trusted: [{ id: "k", key: publicKey }], decide: async () => ({ block: false, trustLabel: "trusted", findings: [], reason: "" }) as never,
    });
  },
  "skills: remove": () => removeSkill("seeded-skill", ws),
  "skills: scan": () => { recordScanVerdict("k", "trusted", 0); },
  "skills: publish": () => new LocalRegistryPublisher(join(omp, "skill-registry")).publish({ name: "a-skill", version: "1.0.0", content: "x", digest: "d" } as never),
  "usage: ledger": async () => { setUsageLedgerStore(join(omp, "agent", "lucid-usage-ledger.json")); await usageLedger({ root: join(omp, "agent", "sessions") }); },
  "usage: activity": async () => { setCodeActivityStore(join(omp, "agent", "lucid-code-activity.json")); await codeActivity({ workspaces: [root] }); },
  "reports: brief": () => saveBrief("b1", "executive", "# one"),
  "reports: archive": () => archiveBrief("seed-evals.md"),
  "reports: restore": () => restoreBrief("old-evals.md"),
  "reports: delete": () => deleteBrief("gone-evals.md"),
  "voice: whisper": () => stageWhisperBinary(join(omp, "whisper", "bin"), { fetchImpl: (() => { throw new Error("asked the network"); }) as never }),
  "voice: whistle": () => stageWhistleAssets({ fetchImpl: (() => { throw new Error("asked the network"); }) as never }, join(omp, "whistle")),
  "incidents: seen": () => markIncidentSeen(process.env.TEST_INCIDENT!),
  "incidents: update": () => updateIncident(process.env.TEST_INCIDENT!, { outcome: "recovered" as never, summary: "changed" }),
  "knowledge: registry": () => KgRegistry.open(join(omp, "kg_registry.json")).ensureDefault({ name: "n", dbPath: join(omp, "kb_graph.duckdb") }),
  "knowledge: graph": async () => { (await KbGraphStore.open(join(omp, "kb_graph.duckdb"))).close(); },
  "knowledge: vectors": async () => { (await KnowledgeStore.open(join(omp, "kb_graph_vec.duckdb"))).close(); },
  "knowledge: asset": () => storeAsset({ kind: "image", name: "a.png", data: png }),
  "knowledge: asset removed": () => removeAsset(process.env.TEST_ASSET!),
  "knowledge: upload": () => saveChatUpload(new Response("[]").body, "a.json"),
  "knowledge: pack log": () => logPackAttempt({ source: "test", result: { ok: false, stage: "manifest", error: "test" } }),
  "personal: store": () => setupPersonal("a long passphrase"),
  "personal: store itself": () => PersonalStore.createWithKey(join(omp, "lucid-personal-2.kg.enc"), randomBytes(32)),
  "personal: protectors": () => writeProtectors(join(omp, "p.protectors.json"), createProtectors(randomBytes(32), "a long passphrase")),
  // An open of the store writes nothing of its own here, and is refused all the same: only its owner reads the key.
  // Nothing of what is opened goes to the output.
  "personal: opened with the passphrase": () => { PersonalStore.openWithPassphrase(join(omp, "lucid-personal.kg.enc"), "a long passphrase"); },
  "personal: key unwrapped": () => { PersonalStore.unwrapPassphraseDek(join(omp, "lucid-personal.kg.enc"), "a long passphrase"); },
  "personal: opened with a key": () => { PersonalStore.openWithKey(join(omp, "lucid-personal.kg.enc"), randomBytes(32)); },
  "personal: unlock with a key": () => unlockPersonalWithKey(randomBytes(32).toString("base64")),
  "personal: unlock the second": () => unlockCui("another long passphrase"),
  "personal: unlock": () => unlockPersonal("a long passphrase"),
  "personal: destroy": () => destroyCui(),
  "personal: second store": () => setupCui("another long passphrase"),
  "extras: role": () => useDemoPack(),
  "extras: trainer": async () => { (await TrainerStore.open(join(omp, "trainer.duckdb"))).close(); },
  "settings: background": () => saveChatBg({ image: "data:image/png;base64,AA==" }),
  "settings: agents": () => upsertRemoteAgent({ name: "a", command: "true" }),
  "settings: gitignore": () => ensureGitignored(ws, ".env"),
  "settings: journal": () => reblankMaterializedJournal(),
  "settings: env import": () => importEnvFile(ws, ".env", { blank: true, gitignore: true }),
  "settings: env written": () => materializeEnvFile(ws, ".env", 1),
  "settings: env blanked": () => unmaterializeEnvFile(ws, ".env"),
  "settings: all env blanked": () => unmaterializeAll(),
  "always: block": () => recordBlock({ tool: "t", reason: "r" }),
  "always: event": () => recordSkillActivated({ command: "a", name: "a-skill", source: "bundled" }),
  "always: incident": () => { if (!recordIncident(incident)) throw new Error("not recorded"); },
};
const out: Record<string, string> = {};
for (const [name, call] of Object.entries(calls)) {
  try { out[name] = JSON.stringify(await call()) ?? "done"; } catch (e) { out[name] = `${(e as Error).name}: ${(e as Error).message}`; }
}
console.log(JSON.stringify(out));
process.exit(0);
