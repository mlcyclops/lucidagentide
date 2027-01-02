// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The groups editor, preview-files and network-rules with the front door owning them, as the built-in table says, before the REAL
// engine (desktop/dev.ts): every route is answered by the Rust program, a save goes through the real scanner, an app
// start is in the engine's audit, the preview frame is served here and a markdown file or a frame ticket by the engine, the engine reads the network rules Rust wrote, and the engine writes on after the groups go back to it. Run by hand like
// real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_center.ts BINARY'

import { chmodSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

// Beside the Rust app, where the engine takes frame tickets (ADR-R010).
const L = await lucid(() => "", { LUCID_COMPANION: "1" });
const { home, ws, ask, reply } = L;
const GROUPS = ["editor", "preview-files", "network-rules"];

interface Entry { id: string; pattern: string; project?: string }
type Saved = { ok: boolean; blocked?: boolean; sha256?: string };

await L.run(async () => {
  const door = await L.start();

  const file = join(home, "ws", "a.txt");
  const saved = await reply<Saved>("/api/editor/save", "POST", { path: file, content: "one\n" });
  check("the editor saves", saved.by === "rust" && saved.data.ok, saved);
  const read = await reply<{ content: string; sha256: string }>("/api/editor/file", "POST", { path: file });
  check("the editor reads it", read.by === "rust" && read.data.content === "one\n" && read.data.sha256 === saved.data.sha256, read);
  const hidden = await reply<Saved>("/api/editor/save", "POST", { path: file, content: "a\u200b\u202eb", baseSha: read.data.sha256 });
  check("the real scanner blocks hidden characters", hidden.data.blocked === true && readFileSync(file, "utf8") === "one\n", hidden);

  const added = await reply<Entry>("/api/whitelist", "POST", { id: "a", pattern: "example.com", scope: "project" });
  check("a site is allowed", added.by === "rust" && added.data.project === ws, added);
  check("the list", (await reply<Entry[]>("/api/whitelist")).data.map((e) => e.id).join() === "a");
  const posture = await reply<{ allowAll: boolean; unreadable: string[] }>("/api/whitelist/posture", "POST", { allowAll: false });
  check("the posture", posture.by === "rust" && !posture.data.allowAll && posture.data.unreadable.length === 0, posture);
  const gone = await ask("POST", "/api/whitelist/remove", { id: "none" });
  check("a removal", !gone.headers.has("date") && gone.status === 200);

  const app = join(home, "app");
  mkdirSync(join(app, "node_modules", "electron", "dist"), { recursive: true });
  writeFileSync(join(app, "package.json"), JSON.stringify({ devDependencies: { electron: "1" } }));
  writeFileSync(join(app, "index.html"), "<p/>");
  writeFileSync(join(app, "node_modules", "electron", "dist", "electron"), "#!/bin/sh\n");
  chmodSync(join(app, "node_modules", "electron", "dist", "electron"), 0o755);
  const page = encodeURIComponent(join(app, "index.html"));
  const shown = await reply<{ kind: string }>(`/api/preview/file?path=${page}`);
  check("a page is read", shown.by === "rust" && shown.data.kind === "html", shown);
  check("it resolves", (await reply<{ resolves: boolean }>(`/api/preview/probe?path=${page}`)).data.resolves);
  const local = await reply<{ resolves: boolean; kind: string }>(`/api/preview/probe?remote=1&path=${encodeURIComponent(`http://127.0.0.1:${L.port}/`)}`);
  check("a server here answers", local.by === "rust" && local.data.kind === "remote", local);
  const https = await reply<{ resolves: boolean }>(`/api/preview/probe?remote=1&path=${encodeURIComponent("https://127.0.0.1:1/")}`);
  check("https is the engine's", https.by === "typescript" && !https.data.resolves, https);
  const egress = await reply<{ allow: boolean }>(`/api/preview/egress-check?url=${encodeURIComponent("https://example.com")}`);
  check("the egress check, without a project, asks", egress.by === "rust" && !egress.data.allow, egress);
  const image = await reply<{ path: string }>("/api/preview/image", "POST", { dataUrl: "data:image/png;base64,aGk=" });
  check("an image page is in the workspace", image.by === "rust" && image.data.path.startsWith(join(ws, ".omp", "images")), image);
  const noToken = { "x-lucid-token": "" };
  const served = await ask("GET", `/api/preview/serve?path=${encodeURIComponent(image.data.path)}&t=${"ui".padEnd(64, "0")}`, undefined, noToken);
  check("the front door serves it, the token in its address", !served.headers.has("date") && served.headers.get("content-security-policy")?.includes("connect-src 'none'") && (await served.text()).includes("data:image/png;base64,aGk="));
  check("without a token it does not", (await ask("GET", `/api/preview/serve?path=${page}`, undefined, noToken)).status === 403);
  const report = join(ws, "report.md");
  writeFileSync(report, "# Report\n");
  const rendered = await ask("GET", `/api/preview/serve?path=${encodeURIComponent(report)}`);
  check("a markdown file is rendered by the engine", rendered.headers.has("date") && (await rendered.text()).includes("<h1>Report</h1>"));
  const address = `/api/preview/serve?path=${page}`;
  const ticket = "0123456789abcdef".repeat(2);
  check("a frame ticket is registered", ((await (await ask("POST", "/api/frame-ticket", { ticket, address })).json()) as { ok: boolean }).ok);
  const ticketed = await ask("GET", `${address}&k=${ticket}`, undefined, noToken);
  check("the engine serves the address of the ticket", ticketed.status === 200 && ticketed.headers.has("date") && (await ticketed.text()).includes("<p/>"), ticketed.status);
  const other = await ask("GET", `/api/preview/serve?path=${encodeURIComponent(report)}&k=${ticket}`, undefined, noToken);
  check("and no other", other.status === 403, other.status);
  const started = await reply<{ launched: boolean }>("/api/preview/electron-launch", "POST", { path: join(app, "index.html") });
  check("the app starts", started.by === "rust" && started.data.launched, started);
  const audit = join(home, ".omp", "lucid-audit.jsonl");
  await until("the audit", async () => readFileSync(audit, "utf8").includes("user launched Electron app"));
  check("the start is in the engine's audit", true);

  await L.give(door, Object.fromEntries(GROUPS.map((g) => [g, "typescript" as const])));
  await until("the engine's turn", async () => (await reply("/api/whitelist")).by === "typescript");
  const theirs = await reply<Entry[]>("/api/whitelist");
  check("the engine reads what Rust wrote", theirs.data.map((e) => e.id).join() === "a", theirs);
  await reply("/api/whitelist", "POST", { id: "b", pattern: "example.org" });
  check("the engine writes on", (await reply<Entry[]>("/api/whitelist")).data.map((e) => e.id).join() === "a,b");
  const old = await ask("GET", `/api/preview/serve?path=${page}`);
  check("and serves the frame again", old.headers.has("date") && (await old.text()).includes("<p/>"));
  const again = await reply<{ content: string }>("/api/editor/file", "POST", { path: file });
  check("the editor is the engine's again", again.by === "typescript" && again.data.content === "one\n", again);
  await L.stop(door);
});
