// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/acp.ts: rpcError, the one pure function. The client itself is covered by
// src/acp/tests/ts_acp.rs against real child processes.
import { rpcError } from "../../../../desktop/acp.ts";

const MESSAGES: unknown[] = [undefined, "", "boom", "é🦀 failed", 5, null, "x".repeat(499), "🦀".repeat(400)];
const CODES: unknown[] = [undefined, 0, 1, -32603, 1.5, "E_X", null, true];
const DATA: unknown[] = [undefined, null, "", "boom", "403 Request not allowed", 0, false, 7, [1, "a", null], { details: "d", n: 1.5, deep: { z: 1, a: "é" } }, "y".repeat(600)];
const PRIMITIVES: unknown[] = ["plain", "", 5, 0, true, false, null, 1.5];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  // JSON cannot carry `undefined`, so absent keys are absent from `in` too.
  const errors: unknown[] = [
    ...MESSAGES.flatMap((message) => CODES.flatMap((code) => DATA.map((data) => JSON.parse(JSON.stringify({ message, code, data }))))),
    ...PRIMITIVES, [], [1], {},
  ];
  return {
    rpc_error: errors.map((error) => {
      const e = rpcError(error);
      return { in: error, out: { message: e.message, code: e.code ?? null, data: e.data ?? null } };
    }),
  };
}
