// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/market_config.ts. in = the env map (absent key = undefined); out = the config with
// absent fields omitted (Rust: None fields are left out of the JSON object).
import { marketBootConfig } from "../../../../desktop/market_config.ts";

const ENVS: Record<string, string>[] = [
  {},
  { LUCID_MARKET_MODE: "" },
  { LUCID_MARKET_MODE: "off" },
  { LUCID_MARKET_MODE: "OFF" },
  { LUCID_MARKET_MODE: " Off\t\n" },
  { LUCID_MARKET_MODE: "stub" },
  { LUCID_MARKET_MODE: "  STUB  " },
  { LUCID_MARKET_MODE: "firebase" },
  { LUCID_MARKET_MODE: "disabled" },
  { LUCID_MARKET_MODE: "o ff" },
  { LUCID_MARKET_MODE: "\u00a0off\u3000" },
  { LUCID_MARKET_MODE: "\ufeffoff" },
  { LUCID_MARKET_MODE: "\u0085off" },
  { LUCID_MARKET_MODE: "\u2028stub\u2029" },
  { LUCID_MARKET_MODE: "\u200boff" },
  { LUCID_MARKET_MODE: "\uff2f\uff26\uff26" },
  { LUCID_MARKET_MODE: "off", LUCID_MARKET_FUNCTIONS_URL: "https://fn.example.com" },
  { LUCID_MARKET_FUNCTIONS_URL: "https://fn.example.com/", LUCID_MARKET_SIGNIN_URL: "https://s.example.com/signin" },
  { LUCID_MARKET_FUNCTIONS_URL: "https://fn.example.com///" },
  { LUCID_MARKET_FUNCTIONS_URL: "/" },
  { LUCID_MARKET_FUNCTIONS_URL: "///" },
  { LUCID_MARKET_FUNCTIONS_URL: "" },
  { LUCID_MARKET_FUNCTIONS_URL: "https://fn.example.com/ " },
  { LUCID_MARKET_FUNCTIONS_URL: "https://fn.example.com\\" },
  { LUCID_MARKET_FUNCTIONS_URL: "https://fn.example.com/a//b/" },
  { LUCID_MARKET_FUNCTIONS_URL: "https://dé.example/ünï/🦀/" },
  { LUCID_MARKET_SIGNIN_URL: "" },
  { LUCID_MARKET_SIGNIN_URL: "https://s.example.com/signin/" },
  { LUCID_FIREBASE_API_KEY: "AIzaOther" },
  { LUCID_FIREBASE_API_KEY: "" },
  { LUCID_FIREBASE_API_KEY: " " },
  { lucid_market_mode: "off" },
  { OTHER: "x" },
];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  return { market_boot_config: ENVS.map((env) => ({ in: env, out: marketBootConfig(env) })) };
}
