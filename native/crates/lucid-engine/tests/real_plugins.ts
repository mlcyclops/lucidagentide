// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group plugins with the front door owning it as the built-in table says, before the REAL engine
// (desktop/dev.ts): a package from a file is checked, installed and started by Rust, the engine is told what runs, and
// after the group goes back the engine reads what Rust wrote. Programs of a server plugin end before the engine runs
// them, and one with changed files reaches the security log. Run by hand like real_engine.ts:
//
//   bun native/crates/lucid-engine/tests/real_plugins.ts BINARY

import { createHash } from "node:crypto";
import { appendFileSync, existsSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { zipEntries } from "../../../../harness/kb/zip.ts";
import { check, lucid, until } from "./real_common.ts";

// The server plugins run under the app's program, which the desktop app names: a Bun under another name, as that
// program reads no settings of Bun's and gets no start folder of LUCID's. Inside the namespace of tools/live_tests.ts
// no folder gets one: what root owns reads as nobody's there.
const program = mkdtempSync(join(tmpdir(), "lucid-real-program-"));
symlinkSync(process.execPath, join(program, "electron"));
const L = await lucid(() => "", { LUCID_ELECTRON_EXE: join(program, "electron") });
const { ws, data, reply } = L;

/** An unsigned package of `files`, in the workspace. */
function packed(id: string, kind: string, entry: object, files: Record<string, string>): string {
  const manifest = {
    schema: 1, id, name: "Live", version: "1.0.0", publisher: "Someone", license: "MIT", tier: "free", section: "civilian",
    kind, entry, permissions: [],
    files: Object.fromEntries(Object.entries(files).map(([n, d]) => [n, createHash("sha256").update(d).digest("hex")])),
  };
  const pack = join(ws, `${id}.lplugin.zip`);
  writeFileSync(pack, zipEntries([{ name: "lucid-plugin.json", data: Buffer.from(JSON.stringify(manifest)) }, ...Object.entries(files).map(([name, d]) => ({ name, data: Buffer.from(d) }))]));
  return pack;
}
const files: Record<string, string> = { LICENSE: "MIT\n", "web/index.html": "<p>live</p>\n" };
const pack = packed("live-web", "web", { root: "web", index: "index.html" }, files);

/** A server plugin that says which processes ran it, is healthy `late` ms after its start, and takes 1 s to end. */
const server = (late: number): string => `
const { appendFileSync } = require("node:fs");
appendFileSync(require("node:path").join(process.env.LUCID_PLUGIN_DATA, "pids"), process.pid + "\\n");
const ready = Date.now() + ${late};
process.on("SIGTERM", () => setTimeout(() => process.exit(0), 1000));
require("node:http").createServer((q, s) => { s.statusCode = Date.now() < ready ? 503 : 200; s.end(); }).listen(Number(process.env.PORT), process.env.HOST);
`;
const pids = (id: string): number[] => {
  const file = join(data, "plugin-data", id, "pids");
  return existsSync(file) ? readFileSync(file, "utf8").trim().split("\n").map(Number) : [];
};
const alive = (pid: number): boolean => { try { process.kill(pid, 0); return true; } catch { return false; } };
const SERVERS = ["aa-slow", "bb-fast"];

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

  // Server plugins, Rust's again.
  let next = await L.start();
  for (const [id, late] of [["aa-slow", 3_000], ["bb-fast", 0]] as const) {
    const file = packed(id, "server", { main: "app.cjs", healthPath: "/health" }, { LICENSE: "MIT\n", "app.cjs": server(late) });
    const looked = await reply<Done>("/api/plugins/inspect-file", "POST", { path: file });
    const put = await reply<Done>("/api/plugins/install-file", "POST", { path: file, sha256: looked.data.sha256, acceptUnsigned: true });
    const started = await reply<Done>("/api/plugins/start", "POST", { id });
    check(`${id} installs and starts`, put.data.ok && started.by === "rust" && started.data.ok, { put, started });
  }
  await L.stop(next);

  const changed = join(data, "plugins", "bb-fast", "1.0.0", "app.cjs");
  const whole = readFileSync(changed, "utf8");
  appendFileSync(changed, "// changed\n");
  next = await L.start();
  await until("the refused plugin in the security log", async () => (await (await L.ask("GET", "/api/security")).text()).includes("plugin_autostart"));
  check("a plugin with changed files is not started and is reported", pids("bb-fast").length === 1);
  writeFileSync(changed, whole);
  const again2 = await reply<Done>("/api/plugins/start", "POST", { id: "bb-fast" });
  check("and starts once whole", again2.data.ok, again2);
  await L.stop(next);

  // The group goes back while Rust still starts what was running.
  const before = pids("aa-slow").length;
  next = await L.start();
  await until("the start at launch", async () => pids("aa-slow").length > before);
  await L.give(next, { plugins: "typescript" });
  await until("both under the engine", async () => {
    const r = await reply<List>("/api/plugins");
    return r.by === "typescript" && SERVERS.every((id) => r.data.plugins.find((p) => p.id === id)?.state === "running");
  });
  const running2 = SERVERS.map((id) => pids(id).filter(alive));
  check("one copy of each runs, the engine's", running2.every((p) => p.length === 1), { running2, all: SERVERS.map(pids) });
  await L.stop(next);
});
rmSync(program, { recursive: true, force: true });
