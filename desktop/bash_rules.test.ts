// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { bashRules } from "./bash_rules.ts";

test("what the user and the project deny stays, and LUCID adds no rule of its own", () => {
  expect(bashRules([])).toEqual([]);
  expect(bashRules([null, "allow", [{ match: "rm *", approval: "deny" }, { match: "x", approval: "prompt" }, 1, null]])).toEqual([{ match: "rm *", approval: "deny" }]);
  expect(bashRules([[{ match: "git push*", approval: " Deny " }, { match: "*", approval: "allow" }], [{ match: "curl *", approval: "deny" }]]))
    .toEqual([{ match: "git push*", approval: " Deny " }, { match: "curl *", approval: "deny" }]);
  expect(bashRules([[{ paths: ["/a"], patterns: [{ match: "x", approval: "ALLOW" }, { match: "y", approval: "deny" }] }]]))
    .toEqual([{ paths: ["/a"], patterns: [{ match: "y", approval: "deny" }] }]);
});
