// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { GATEWAY, MAJORS, OTHERS, signedInToOmp, type VaultRow } from "./auth_status.ts";
import { noAccountInUse, turnError } from "./provider_error.ts";

const dir = mkdtempSync(join(tmpdir(), "lucid-turn-error-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
const session = (...messages: object[]): string => {
  const file = join(dir, "s.jsonl");
  writeFileSync(file, messages.map((message) => JSON.stringify({ type: "message", message })).join("\n") + "\n");
  return file;
};
const refused = { role: "assistant", stopReason: "error", errorStatus: 401, errorMessage: "401 Incorrect API key provided", timestamp: 2000 };

describe("turnError", () => {
  test("a refused request is an error with its status", () => {
    expect(turnError(session({ role: "user" }, refused), 1000)).toEqual({ status: 401, message: "401 Incorrect API key provided" });
  });
  test("a normal reply, an earlier turn's refusal and a missing file are not", () => {
    expect(turnError(session(refused, { role: "user" }, { role: "assistant", stopReason: "stop", timestamp: 3000 }), 1000)).toBeNull();
    expect(turnError(session(refused), 2500)).toBeNull();
    expect(turnError(join(dir, "none.jsonl"), 0)).toBeNull();
  });
});

describe("noAccountInUse", () => {
  const providers = [{ id: "xai", name: "xAI", env: "XAI_API_KEY", oauthId: "xai-oauth" }];
  const no = async () => false;
  test("saved accounts, none in use and no key: not sent", async () => {
    expect(await noAccountInUse("xai/grok", providers, { xai: [{ active: false }] }, {}, no)).toContain("No xAI account is in use");
  });
  test("an account in use, a key in the environment or no saved account: sent", async () => {
    expect(await noAccountInUse("xai/grok", providers, { xai: [{ active: true }] }, {}, no)).toBeUndefined();
    expect(await noAccountInUse("xai/grok", providers, { xai: [{ active: false }] }, { XAI_API_KEY: "k" }, no)).toBeUndefined();
    expect(await noAccountInUse("xai/grok", providers, {}, {}, no)).toBeUndefined();
    expect(await noAccountInUse("other/model", providers, { xai: [{ active: false }] }, {}, no)).toBeUndefined();
  });
  test("omp signs in another way, or nobody can tell: sent", async () => {
    const asked: string[][] = [];
    expect(await noAccountInUse("xai-oauth/grok", providers, { xai: [{ active: false }] }, {}, async (ids) => { asked.push(ids); return true; })).toBeUndefined();
    expect(asked).toEqual([["xai", "xai-oauth"]]);
    expect(await noAccountInUse("xai/grok", providers, { xai: [{ active: false }] }, {}, () => Promise.reject(new Error("locked")))).toBeUndefined();
  });
  test("every provider LUCID lists: one with a sign-in of its own beside the key is sent, the others are stopped", async () => {
    const all = [...GATEWAY, ...MAJORS, ...OTHERS];
    const sent: string[] = [];
    for (const p of all) if (!(await noAccountInUse(`${p.id}/m`, all, { [p.id]: [{ active: false }] }, {}, no))) sent.push(p.id);
    expect(sent).toEqual(["azure", "google-vertex", "amazon-bedrock"]);
  });
});

describe("signedInToOmp", () => {
  const row = (provider: string, credential_type: string, disabled_cause: string | null = null): VaultRow => ({ provider, credential_type, identity_key: null, disabled_cause });
  const models = join(dir, "models.yml");
  const names = ["XAI_OAUTH_TOKEN", "ANTHROPIC_OAUTH_TOKEN", "COPILOT_GITHUB_TOKEN"];
  const kept = names.map((n) => process.env[n]);
  const clear = () => { for (const n of names) delete process.env[n]; rmSync(models, { force: true }); };
  afterAll(() => { clear(); names.forEach((n, i) => { if (kept[i] !== undefined) process.env[n] = kept[i]; }); });

  test("what omp holds itself, a name only omp reads, and its models file", async () => {
    clear();
    const ids = ["xai", "xai-oauth"];
    expect(await signedInToOmp(ids, [], models)).toBe(false);
    expect(await signedInToOmp(ids, [row("xai-oauth", "oauth", "parked"), row("openrouter", "api_key")], models)).toBe(false);
    expect(await signedInToOmp(ids, [row("xai-oauth", "oauth")], models)).toBe(true);
    expect(await signedInToOmp(ids, [row("xai", "api_key")], models)).toBe(true);
    for (const [name, id] of [["ANTHROPIC_OAUTH_TOKEN", "anthropic"], ["COPILOT_GITHUB_TOKEN", "github-copilot"]] as const) {
      expect(await signedInToOmp([id], [], models)).toBe(false);
      process.env[name] = "t";
      expect(await signedInToOmp([id], [], models)).toBe(true);
    }
    writeFileSync(models, "providers:\n  xai:\n    apiKey: k\n");
    expect(await signedInToOmp(ids, [], models)).toBe(true);
    expect(await signedInToOmp(["groq"], [], models)).toBe(false);
    writeFileSync(models, "providers: [\n");
    expect(await signedInToOmp(["groq"], [], models)).toBe(true);
  });
});
