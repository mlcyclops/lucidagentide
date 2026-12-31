// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { turnError } from "./provider_error.ts";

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
