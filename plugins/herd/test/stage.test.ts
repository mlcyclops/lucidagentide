// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Herd (ADR-0541): `bun plugins/herd/stage.ts <outDir>` writes exactly what the packer needs, and
// both bundles load. server.js holds no npm package (it runs under Electron's Node); client.js keeps
// its npm packages external (the IDE's own copies, through NODE_PATH).

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { isBuiltin } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { validatePluginManifest } from "../../../harness/plugins/package.ts";
import { stageHerd } from "../stage.ts";

const REPO = join(import.meta.dir, "..", "..", "..");
let out: string;

beforeAll(async () => {
  out = join(mkdtempSync(join(tmpdir(), "herd-stage-")), "stage");
  await stageHerd(out);
}, 60_000);
afterAll(() => rmSync(join(out, ".."), { recursive: true, force: true }));

describe("stage", () => {
  test("four files: server.js, client.js, the manifest without files, the license", () => {
    expect(readdirSync(out).sort()).toEqual(["LICENSE", "client.js", "lucid-plugin.json", "server.js"]);
    const m = JSON.parse(readFileSync(join(out, "lucid-plugin.json"), "utf8"));
    expect(m).toMatchObject({
      schema: 1, id: "herd", name: "Herd", version: JSON.parse(readFileSync(join(REPO, "plugins", "herd", "lucid-plugin.json"), "utf8")).version, publisher: "TECHLEAD 187 LLC", tier: "free", section: "civilian", kind: "server",
      entry: { main: "server.js", healthPath: "/healthz" }, permissions: ["network:loopback", "fs:plugin-data"],
    });
    expect("files" in m).toBe(false);
    expect(validatePluginManifest(m, { requireFiles: false }).ok).toBe(true);
    expect(readFileSync(join(out, "LICENSE"), "utf8")).toContain("Business Source License 1.1");
  });

  test("server.js is CommonJS with no npm package; client.js imports only the classic pi-tui alias by name", () => {
    const server = readFileSync(join(out, "server.js"), "utf8");
    expect(server).not.toContain("@oh-my-pi/");
    expect(server).not.toMatch(/^import /m);
    // Herd 0.2.1 packages built before ADR-0723 import "@oh-my-pi/pi-tui", which since omp 19 has no
    // matchesKey: the plugin then dies at load with "Export named 'matchesKey' not found".
    const client = readFileSync(join(out, "client.js"), "utf8");
    expect(client).toContain(`from "@oh-my-pi/pi-tui-classic"`);
    expect(client).not.toMatch(/from "@oh-my-pi\/pi-tui"/);
    // No other package by name: a subpath like "@oh-my-pi/pi-utils/chalk" does not load through NODE_PATH.
    const named = [...client.matchAll(/^(?:import|export)\b[^"']*?\bfrom "([^"]+)";?$/gm)].map((m) => m[1]!).filter((n) => !isBuiltin(n));
    expect([...new Set(named)]).toEqual(["@oh-my-pi/pi-tui-classic"]);
  });

  test("server.js loads and refuses to run outside the plugin runtime", () => {
    const r = Bun.spawnSync([process.execPath, join(out, "server.js")], {
      env: { ...process.env, PORT: "", LUCID_PLUGIN_DATA: "", LUCID_PLUGIN_ROOT: "" },
      stdout: "pipe", stderr: "pipe",
    });
    expect({ code: r.exitCode, stderr: r.stderr.toString() }).toMatchObject({ code: 2, stderr: expect.stringContaining("lucid herd") });
  });

  test("client.js loads against the IDE's node_modules and prints its help", () => {
    // An empty install cache: nothing may load from a copy Bun fetched or kept, only through NODE_PATH.
    const r = Bun.spawnSync([process.execPath, join(out, "client.js"), "--help"], {
      env: { ...process.env, NODE_PATH: join(REPO, "node_modules"), LUCID_PLUGIN_DATA: join(out, "..", "data"), BUN_INSTALL_CACHE_DIR: join(out, "..", "no-cache") },
      stdout: "pipe", stderr: "pipe",
    });
    expect({ code: r.exitCode, stderr: r.stderr.toString() }).toMatchObject({ code: 0 });
    expect(r.stdout.toString()).toContain("lucid herd server start|stop");
  });
});
