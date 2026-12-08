// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { join } from "node:path";
import { vendorDir, vendoredSourceArgs } from "./cargo_vendor.ts";

const CRATE = join("repo", "native", "lucid-pty");

/** Parse the `--config key=value` pairs back into a map, decoding the TOML basic-string values. */
function configs(args: string[]): Map<string, string> {
  const out = new Map<string, string>();
  args.forEach((a, i) => {
    if (a !== "--config") return;
    const pair = args[i + 1];
    const eq = pair.indexOf("=");
    out.set(pair.slice(0, eq), JSON.parse(pair.slice(eq + 1)));
  });
  return out;
}

describe("vendoredSourceArgs", () => {
  test("no vendor folder: a normal connected build with no extra arguments", () => {
    expect(vendoredSourceArgs(CRATE, () => false)).toEqual([]);
  });

  test("vendor folder present: offline, with crates.io replaced by that folder", () => {
    const seen: string[] = [];
    const args = vendoredSourceArgs(CRATE, (p) => {
      seen.push(p);
      return true;
    });
    expect(seen).toEqual([vendorDir(CRATE)]);
    expect(args).toContain("--offline");
    const cfg = configs(args);
    const replacement = cfg.get("source.crates-io.replace-with");
    expect(replacement).toBeTruthy();
    expect(cfg.get(`source.${replacement}.directory`)).toBe(vendorDir(CRATE));
  });

  test("a Windows path survives as a TOML string", () => {
    const crate = "C:\\Users\\builder\\lucid\\native\\lucid-holder";
    const cfg = configs(vendoredSourceArgs(crate, () => true));
    expect(cfg.get("source.vendored-sources.directory")).toBe(vendorDir(crate));
  });
});
