// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { bashRules } from "./bash_rules.ts";

test("without a rule that allows a command LUCID adds none", () => {
  expect(bashRules([])).toEqual([]);
  expect(bashRules([null, "allow", [{ match: "rm *", approval: "deny" }, { match: "x", approval: "prompt" }, 1, null]])).toEqual([]);
});

test("with one, what the user and the project deny stays and the rest asks", () => {
  const ask = { match: "*", approval: "prompt" };
  expect(bashRules([[{ match: "git push*", approval: " Deny " }, { match: "*", approval: "allow" }], [{ match: "curl *", approval: "deny" }]]))
    .toEqual([{ match: "git push*", approval: " Deny " }, { match: "curl *", approval: "deny" }, ask]);
  expect(bashRules([[{ paths: ["/a"], patterns: [{ match: "x", approval: "ALLOW" }, { match: "y", approval: "deny" }] }]]))
    .toEqual([{ paths: ["/a"], patterns: [{ match: "y", approval: "deny" }] }, ask]);
});
