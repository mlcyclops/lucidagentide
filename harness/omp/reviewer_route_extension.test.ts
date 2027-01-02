// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/reviewer_route_extension.test.ts - P-MODEL.14 (ADR-0839): the reviewer's candidate order, through
// omp's own extension runner in a real (mock-model) session, and the engine's rule for when the extension loads.

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { initializeExtensions } from "@oh-my-pi/pi-coding-agent/modes/runtime-init";
import { reviewerRouteArgs } from "../../desktop/acp_backend.ts";
import { __resetManagedCache } from "../../desktop/managed_config.ts";
import { setAsksage } from "../../desktop/settings_store.ts";
import { createEchoSession } from "../testing/echo.ts";
import reviewerRouteExtension, { otherProviderFirst } from "./reviewer_route_extension.ts";

const ASTRA = "openai-codex/gpt-6.3-astra";
const OPUS = "anthropic/claude-opus-5-6";

describe("otherProviderFirst", () => {
  test("the session's own provider goes last, in both directions", () => {
    expect(otherProviderFirst([ASTRA, OPUS], "openai-codex")).toEqual([OPUS, ASTRA]);
    expect(otherProviderFirst([OPUS, ASTRA], "anthropic")).toEqual([ASTRA, OPUS]);
  });

  test("the rest of the order is kept, and no candidate is added or lost", () => {
    expect(otherProviderFirst([`${ASTRA}:high`, OPUS, "openai-codex/gpt-6.2-sol", "google/gemini-4-argon"], "openai-codex"))
      .toEqual([OPUS, "google/gemini-4-argon", `${ASTRA}:high`, "openai-codex/gpt-6.2-sol"]);
  });

  test("the own provider is last even when it was not first, so an unavailable first choice falls to a third provider", () => {
    expect(otherProviderFirst([ASTRA, OPUS, "google/gemini-4-argon"], "anthropic")).toEqual([ASTRA, "google/gemini-4-argon", OPUS]);
  });

  test("left alone: already last, one provider only, unqualified or no candidates, a longer provider name", () => {
    expect(otherProviderFirst([ASTRA, OPUS], "anthropic")).toBeNull();
    expect(otherProviderFirst([ASTRA, "openai-codex/gpt-6.2-sol"], "openai-codex")).toBeNull();
    expect(otherProviderFirst(["fable-5-2", "opus-5-6"], "anthropic")).toBeNull();
    expect(otherProviderFirst([], "anthropic")).toBeNull();
    expect(otherProviderFirst([ASTRA, OPUS], "openai")).toBeNull();
  });
});

test("omp's runner takes the new order for a user's reviewer list; role lists and other agents keep theirs", async () => {
  const { session, cleanup } = await createEchoSession({ extensions: [reviewerRouteExtension], disableExtensionDiscovery: true });
  try {
    const report = (_: unknown, error?: Error): never => { throw error ?? new Error("extension error"); };
    await initializeExtensions(session, { reportSendError: report, reportRuntimeError: report }); // gives handlers ctx.model, as the ACP host does
    const own = `${session.model!.provider}/echo-model`;
    const spawn = (agent: string, patterns: string[], modelRole?: string) =>
      session.extensionRunner!.emitBeforeSubagentSpawn({ type: "before_subagent_spawn", agent, invocationKind: "task", patterns, modelRole });
    expect(await spawn("reviewer", [own, OPUS], "slow")).toBeUndefined();
    expect((await spawn("reviewer", [own, OPUS]))?.model).toEqual([OPUS, own]);
    expect(await spawn("reviewer", [OPUS, own])).toBeUndefined();
    expect(await spawn("task", [own, OPUS])).toBeUndefined();
  } finally {
    await session.dispose();
    cleanup();
  }
});

describe("when the engine loads it", () => {
  const saved = { gui: process.env.LUCID_GUI_SETTINGS_FILE, managed: process.env.LUCID_MANAGED_CONFIG };
  let dir = "";
  const managed = (config: unknown): void => {
    writeFileSync(join(dir, "managed.json"), JSON.stringify(config));
    __resetManagedCache();
  };

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "lucid-reviewer-route-"));
    process.env.LUCID_GUI_SETTINGS_FILE = join(dir, "lucid-gui.json");
    process.env.LUCID_MANAGED_CONFIG = join(dir, "managed.json");
    managed({});
  });
  afterEach(() => {
    if (saved.gui === undefined) delete process.env.LUCID_GUI_SETTINGS_FILE; else process.env.LUCID_GUI_SETTINGS_FILE = saved.gui;
    if (saved.managed === undefined) delete process.env.LUCID_MANAGED_CONFIG; else process.env.LUCID_MANAGED_CONFIG = saved.managed;
    __resetManagedCache();
    rmSync(dir, { recursive: true, force: true });
  });

  test("loaded without a restriction; not under AskSage lockdown", () => {
    expect(reviewerRouteArgs()).toEqual(["-e", expect.stringContaining("reviewer_route_extension.ts")]);
    setAsksage({ only: true });
    expect(reviewerRouteArgs()).toEqual([]);
  });

  test("not under a managed model restriction, so a reorder cannot reach a model the policy forbids", () => {
    for (const models of [{ allowed: ["openai-codex/"] }, { denied: ["opus"] }, { lock: true }, { asksageOnly: true }]) {
      managed({ models });
      expect(reviewerRouteArgs()).toEqual([]);
    }
  });
});
