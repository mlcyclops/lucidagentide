// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "personal" with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts), which keeps the chat and asks the front door for the store it may not open: the profile before a
// turn, learning after it (with the model, over /internal/complete), the agent's memory tools on their lent routes,
// the trivia reseed, and a locked store. Home, data root and workspace are temporary folders, the passphrase and every
// fact are made up. Run by hand like real_engine.ts, which also keeps every fetch from leaving the machine:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_personal.ts BINARY'

import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until, type Door } from "./real_common.ts";

const PASS = "a-made-up-passphrase";
const TOLD = "The build runs on the teal cluster.";
const LEARNED = "Deploys to the teal cluster.";
/** What the side process of the agent answers when it is asked to extract the facts of TOLD. */
const EXTRACTED = JSON.stringify([{ kind: "user:preference", entity: "teal cluster", statement: LEARNED, confidence: 0.9 }]);

const L = await lucid((root) => {
  const steps = join(root, "steps.json");
  writeFileSync(steps, JSON.stringify({ prompts: { [TOLD]: [{ chunk: EXTRACTED }] } }));
  return `require("node:fs").writeFileSync(${JSON.stringify(join(root, "agent-env-"))} + process.pid + ".json", JSON.stringify(process.env));
Object.assign(process.env, { FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: ${JSON.stringify(steps)}, FAKE_ACP_TRACE: ${JSON.stringify(join(root, "trace"))} });`;
});
const { root, data, home, ask, reply } = L;

/** The text of every prompt the chat process, or a side process, was sent. */
const prompts = (side: boolean): string[] => existsSync(join(root, "trace"))
  ? readFileSync(join(root, "trace"), "utf8").split("\n").filter(Boolean)
    .map((l) => JSON.parse(l) as { side: boolean; method?: string; params?: { prompt?: { text?: string }[] } }) // the fake agent's own lines
    .filter((m) => m.side === side && m.method === "session/prompt").map((m) => m.params?.prompt?.[0]?.text ?? "")
  : [];
const chat = async (text: string): Promise<string> => {
  check(`a turn: ${text}`, (await (await ask("POST", "/api/chat", { text })).text()).includes('"done"'));
  return prompts(false).at(-1) ?? "";
};
const agentEnv = (): Record<string, string>[] => readdirSync(root).filter((f) => f.startsWith("agent-env-")).map((f) => JSON.parse(readFileSync(join(root, f), "utf8")) as Record<string, string>);
/** As memory_recall and memory_retain post: to the URL the engine gave the agent, with nothing else. */
const tool = async <T>(name: "RECALL" | "RETAIN", body: unknown): Promise<T> => {
  const url = agentEnv().map((e) => e[`LUCID_KG_${name}_URL`]).find(Boolean);
  check(`the agent was given the ${name.toLowerCase()} route`, url);
  const r = await fetch(url!, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body), signal: AbortSignal.timeout(30_000) });
  const parsed = await r.json() as { ok: boolean; data: T };
  check(`the ${name.toLowerCase()} route answers`, r.status === 200 && parsed.ok, parsed);
  return parsed.data;
};
interface Recalled { ok: boolean; locked?: boolean; hits: { text: string; trust: string }[]; reason?: string }
interface Retained { ok: boolean; locked?: boolean; id?: string; refused?: string }
interface Graph { facts: { statement: string }[] }

await L.run(async () => {
  const door: Door = await L.start();

  console.log("a store made through the front door");
  check("the front door answers for the store", (await reply("/api/personal")).by === "rust");
  await reply("/api/personal/enable", "POST", { enabled: true });
  const setup = await reply<{ ok: boolean }>("/api/personal/setup", "POST", { passphrase: PASS });
  check("set up and unlocked", setup.by === "rust" && setup.data.ok && (await reply<{ unlocked: boolean }>("/api/personal")).data.unlocked, setup);
  const store = join(home, ".omp", "lucid-personal.kg.enc");
  check("the store is sealed on disk", existsSync(store) && !readFileSync(store, "utf8").includes(PASS));
  const own = await (await L.direct("/api/personal")).json() as { code?: string };
  check("the TypeScript engine itself refuses the group", own.code === "not_owner", own);

  console.log("\nthe memory tools, through the lent routes");
  await chat("Hello."); // an agent runs from here on
  const retained = await tool<Retained>("RETAIN", { kind: "preference", subject: "indentation", text: "Prefers tabs over spaces.", sourceTrust: "trusted" });
  check("a fact is retained", retained.ok && retained.id, retained);
  const recalled = await tool<Recalled>("RECALL", { query: "indentation" });
  check("and recalled, not as trusted", recalled.ok && !recalled.locked && recalled.hits.some((h) => h.text === "Prefers tabs over spaces." && h.trust === "untrusted"), recalled);

  console.log("\nthe chat");
  const prompt = await chat("How do I indent?");
  check("the turn carries the profile from the Rust engine", prompt.includes("<user-profile") && prompt.includes("Prefers tabs over spaces") && prompt.endsWith("How do I indent?"), prompt.slice(0, 600));
  await reply("/api/personal/ai-extract", "POST", { enabled: true });
  await chat(TOLD);
  await until("the fact the model extracted", async () => (await reply<Graph>("/api/personal/graph")).data.facts.some((f) => f.statement === LEARNED));
  check("learned after the turn, with the model asked through /internal/complete", prompts(true).some((p) => p.endsWith(TOLD) && p.includes("DURABLE facts")), prompts(true));

  console.log("\nthe trivia reseed");
  await ask("POST", "/api/trivia/reseed", { role: "developer", sources: { kg: true } });
  check("the model is given the graph's texts", prompts(true).some((p) => p.includes("[interests]") && p.includes(LEARNED)), prompts(true).map((p) => p.slice(-400)));

  console.log("\na locked store");
  await reply("/api/personal/lock", "POST", {});
  const locked = await chat("And now?");
  check("the turn says that a locked vault exists, and nothing of it", locked.includes("<encrypted-vault locked=\"true\"") && !locked.includes("tabs over spaces") && !locked.includes("teal cluster"), locked.slice(0, 600));
  const blind = await tool<Recalled>("RECALL", { query: "indentation" });
  check("a recall could not look", blind.ok && blind.locked && blind.hits.length === 0 && blind.reason, blind);
  const refused = await tool<Retained>("RETAIN", { kind: "preference", subject: "editor", text: "Uses a modal editor." });
  check("a retain is refused", !refused.ok && refused.locked && refused.refused, refused);

  console.log("\nwhat must not be anywhere");
  check("the passphrase is in no log", !readFileSync(join(root, "log"), "utf8").includes(PASS));
  check("no agent learns of the door", !agentEnv().some((e) => Object.values(e).some((v) => v.includes("/internal/personal"))));
  check("the data root holds no passphrase", !readdirSync(data).filter((f) => f.endsWith(".json")).some((f) => readFileSync(join(data, f), "utf8").includes(PASS)));
  await L.stop(door);
});
