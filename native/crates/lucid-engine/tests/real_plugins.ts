// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group plugins with the front door owning it as the built-in table says, before the REAL engine
// (desktop/dev.ts): a package from a file is checked, installed and started by Rust, the engine is told what runs, and
// after the group goes back the engine reads what Rust wrote. Run by hand like real_engine.ts:
//
//   bun native/crates/lucid-engine/tests/real_plugins.ts BINARY

import { createHash } from "node:crypto";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { zipEntries } from "../../../../harness/kb/zip.ts";
import { check, lucid, until } from "./real_common.ts";

const L = await lucid(() => "");
const { ws, reply } = L;

const files: Record<string, string> = { LICENSE: "MIT\n", "web/index.html": "<p>live</p>\n" };
const manifest = {
  schema: 1, id: "live-web", name: "Live", version: "1.0.0", publisher: "Someone", license: "MIT", tier: "free", section: "civilian",
  kind: "web", entry: { root: "web", index: "index.html" }, permissions: [],
  files: Object.fromEntries(Object.entries(files).map(([n, d]) => [n, createHash("sha256").update(d).digest("hex")])),
};
const pack = join(ws, "live.lplugin.zip");
writeFileSync(pack, zipEntries([{ name: "lucid-plugin.json", data: Buffer.from(JSON.stringify(manifest)) }, ...Object.entries(files).map(([name, d]) => ({ name, data: Buffer.from(d) }))]));

type Done = { ok: boolean; error?: string; reason?: string; url?: string; id?: string; version?: string; signed?: boolean; sha256?: string; text?: string };
type List = { plugins: { id: string; version: string; state: string; url?: string }[] };
const page = async (url: string): Promise<string> => { try { return await (await fetch(url, { signal: AbortSignal.timeout(60_000) })).text(); } catch { return "closed"; } };
const listed = async (): Promise<{ by: string; one: List["plugins"][number] | undefined }> => {
  const r = await reply<List>("/api/plugins");
  return { by: r.by, one: r.data.plugins.find((p) => p.id === "live-web") };
};

await L.run(async () => {
  const door = await L.start();

  const seen = await reply<Done>("/api/plugins/inspect-file", "POST", { path: pack });
  check("a package file is checked by Rust", seen.by === "rust" && seen.data.ok && seen.data.id === "live-web" && seen.data.signed === false, seen);
  const refused = await reply<Done>("/api/plugins/install-file", "POST", { path: pack, sha256: seen.data.sha256, acceptUnsigned: false });
  check("an unsigned one needs the user's yes", refused.by === "rust" && !refused.data.ok, refused);
  const put = await reply<Done>("/api/plugins/install-file", "POST", { path: pack, sha256: seen.data.sha256, acceptUnsigned: true });
  check("and installs with it", put.by === "rust" && put.data.ok && put.data.version === "1.0.0", put);
  const license = await reply<Done>("/api/plugins/license?id=live-web");
  check("its license is read", license.data.text === "MIT\n", license);
  const started = await reply<Done>("/api/plugins/start", "POST", { id: "live-web" });
  check("it starts", started.by === "rust" && started.data.ok && await page(started.data.url!) === files["web/index.html"], started);
  const running = await listed();
  check("and is listed as running", running.one?.state === "running" && running.one.url === started.data.url, running);
  const worlds = await reply<{ worlds: unknown[] }>("/api/worlds");
  check("Agent Worlds stay the engine's", worlds.by === "typescript" && Array.isArray(worlds.data.worlds), worlds);
  const spokes = await reply<{ plugin?: string }>("/api/remote-spokes");
  check("Rust answers for the hub", spokes.by === "rust" && spokes.data.plugin === "missing", spokes);

  await L.give(door, { plugins: "typescript" });
  await until("the engine's turn", async () => (await listed()).by === "typescript");
  const theirSpokes = await reply<{ plugin?: string }>("/api/remote-spokes");
  check("the engine answers the same for the hub", theirSpokes.by === "typescript" && Bun.deepEquals(theirSpokes.data, spokes.data), theirSpokes);
  // What Rust recorded as running, the engine starts again.
  const theirs = await until("the plugin under the engine", async () => {
    const now = await listed();
    return now.one?.state === "running" ? now : undefined;
  });
  check("the engine reads what Rust installed and runs it", theirs.one!.version === "1.0.0" && await page(theirs.one!.url!) === files["web/index.html"], theirs);
  const again = await reply<Done>("/api/plugins/license?id=live-web");
  check("and the same license", again.by === "typescript" && Bun.deepEquals(again.data, license.data), again);
  const gone = await reply<Done>("/api/plugins/uninstall", "POST", { id: "live-web", keepData: false });
  check("and can remove it", gone.data.ok && (await listed()).one === undefined && await page(theirs.one!.url!) === "closed", gone);
  check("the engine was told what runs", !L.log().includes("was not told what runs"));
  await L.stop(door);
});
