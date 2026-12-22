// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/model_roles.ts.
// - heavy_role_model: in = { chatModel, locked, denied } where the injected allow-list is `(m) => !denied.includes(m)`;
//   out = { result, asked } where `asked` lists the models the allow-list was consulted about, in order (null = undefined).
// - model_roles_overlay_yaml: in = heavy (null = no heavy model); out = the YAML text.
// - write_model_roles_overlay: a file write, not differentially checked here (tests/model_roles.rs covers it with a temp dir).
import { GEMINI_HEAVY_MODEL, heavyRoleModel, modelRolesOverlayYaml } from "../../../../desktop/model_roles.ts";

const HEAVY: [string, boolean, string[]][] = [
  ["google/gemini-3.8-flash", false, []],
  ["google/gemini-3.8-flash", true, []],
  ["google/gemini-3.8-flash", false, [GEMINI_HEAVY_MODEL]],
  ["google/gemini-3.8-flash", false, ["google/gemini-4-carbon"]],
  ["", false, []],
  ["anthropic/claude-opus-5-5", false, []],
  ["openai-codex/gpt-6-sol", false, []],
  ["google-antigravity/gemini-3.8-flash", false, []],
  ["asksage-google/google-gemini-3.5-flash-gov", false, []],
  ["google/claude-sonnet-5-5", false, []],
  ["GOOGLE/GEMINI-4-ARGON", false, []],
  ["Google/Gemini-x", false, []],
  ["google/gemini-", false, []],
  ["google/gemini", false, []],
  ["google/geminí-3", false, []],
  ["google/gem\u0131ni-3", false, []],
  ["google/gemini-3\n", false, []],
  [" google/gemini-3", false, []],
  ["\ngoogle/gemini-3", false, []],
  ["google\\gemini-3", false, []],
  ["google/gemini-🦀", false, []],
  ["google/gemini-x/../../openai/gpt", false, []],
  ["", true, [GEMINI_HEAVY_MODEL]],
];

const YAML: (string | null)[] = [
  null,
  "",
  GEMINI_HEAVY_MODEL,
  "google/gemini-3.8-flash",
  "a",
  'quo"te',
  "back\\slash",
  "line\nbreak\ttab\rcr",
  "ctl\u0001\u001f\u007f\u0008\u000c",
  "ünï cødé 🦀",
  "\u2028\u2029",
  "@default",
  "x".repeat(300),
  " ",
];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  return {
    heavy_role_model: HEAVY.map(([chatModel, locked, denied]) => {
      const asked: string[] = [];
      const result = heavyRoleModel({ chatModel, locked, allowed: (m) => (asked.push(m), !denied.includes(m)) });
      return { in: { chatModel, locked, denied }, out: { result, asked } };
    }),
    model_roles_overlay_yaml: YAML.map((h) => ({ in: h, out: modelRolesOverlayYaml(h) })),
  };
}
