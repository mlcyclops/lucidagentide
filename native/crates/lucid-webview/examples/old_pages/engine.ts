// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: the existing engine over a home folder of its own, and the four single-page entries it serves.

import { mkdirSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { buildFakeOmp } from "../../../../../desktop/scripts/demo_fake_omp.ts";

export const HERE = import.meta.dir;
export const REPO = join(HERE, "..", "..", "..", "..", "..");
const RENDERER = join(REPO, "desktop", "renderer");
/** Built files, served by the engine's own route for renderer files. Removed at the end. */
const PAGES = join(RENDERER, "old-pages");
export const GAME = "deck-guard";
export const GUIDE = "choosing";

/** First-run questions already answered, as for a user who has the app since a while. */
export function seedHome(home: string, extra: Record<string, unknown> = {}): void {
  mkdirSync(join(home, ".omp"), { recursive: true });
  writeFileSync(join(home, ".omp", "lucid-gui.json"), JSON.stringify({
    username: "Trial", email: "trial@example.invalid", userRole: "developer", tourSeen: true, govconCui: false, whatsNewSeen: "99.0.0", theme: "lucid-dark",
    uiPrefs: { "lucid.personalNudged": "1", "lucid.provPromptLater": "1", "lucid.kgw.tour.v1": JSON.stringify({ v: 1, seen: "99.0.0", opens: 1 }), "lucid.suggest.enabled": "0" },
    ...extra,
  }));
}

export function cleanEnv(home: string): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|XDG_(CONFIG|DATA|CACHE|STATE)_HOME)/i.test(k)) env[k] = v;
  return { ...env, HOME: home, USERPROFILE: home };
}

export interface Engine { url: string; token: string; stop: () => Promise<void> }

export async function startEngine(root: string, port: number): Promise<Engine> {
  const home = join(root, "engine-home"), data = join(root, "engine-data"), ws = join(root, "workspace");
  for (const d of [data, ws]) mkdirSync(d, { recursive: true });
  seedHome(home, { workspace: ws });
  const token = Buffer.from(crypto.getRandomValues(new Uint8Array(32))).toString("hex"), nonce = crypto.randomUUID();
  const log = openSync(join(root, "engine.log"), "w");
  const child = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], {
    cwd: REPO, stdin: "ignore", stdout: log, stderr: log, windowsHide: true,
    env: {
      ...cleanEnv(home), PORT: String(port), LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: join(home, ".omp", "lucid-gui.json"),
      LUCID_OMP_BIN: buildFakeOmp(join(root, "shim"), REPO), LUCID_JOB_OS_TASKS: "0", LUCID_BUILD_FLAVOR: "creator",
      LUCID_MAIN_TOKEN: token, LUCID_ENGINE_NONCE: nonce,
    },
  });
  const url = `http://127.0.0.1:${port}`;
  const stop = async (): Promise<void> => { child.kill(); await child.exited; rmSync(PAGES, { recursive: true, force: true }); };
  for (const end = Date.now() + 120_000; ; await Bun.sleep(300)) {
    if (child.exitCode !== null || Date.now() > end) { await stop(); throw new Error(`the engine did not start, see ${join(root, "engine.log")}`); }
    const health = await fetch(`${url}/api/health`).then((r) => r.json() as Promise<{ nonce?: string }>).catch(() => null);
    if (health?.nonce === nonce) break;
  }
  await buildPages(url, token);
  return { url, token, stop };
}

/** Bundle each entry, and wrap it in the app's own index.html, so the page keeps the app's content policy. */
async function buildPages(url: string, token: string): Promise<void> {
  mkdirSync(PAGES, { recursive: true });
  const index = readFileSync(join(RENDERER, "index.html"), "utf8");
  for (const name of ["world", "viz", "creator", "game", "guide", "trainer"]) {
    const out = await Bun.build({ entrypoints: [join(HERE, "pages", `${name}.ts`)], target: "browser", minify: true });
    if (!out.success) throw new Error(out.logs.join("\n"));
    writeFileSync(join(PAGES, `${name}.js`), await out.outputs[0]!.text());
    // The full-screen views leave 40 px for the app's title bar, which is the window's own here.
    const style = `<style>.viz-view{inset:0 !important}</style>`;
    writeFileSync(join(PAGES, `${name}.html`), index.replace("<head>", `<head>\n  <base href="/" />`).replace("/app.js", `/old-pages/${name}.js`).replace("</head>", `${style}</head>`));
  }
  // The game and the guide as the Preview panel gets them: the engine's own answer, its content policy kept as a meta
  // tag. Asked for with the token in a header; the page itself then needs none.
  const headers = { "x-lucid-token": token };
  for (const [name, list, id] of [["game", "/api/arcade/games", GAME], ["guide", "/api/guides", GUIDE]] as const) {
    const files = (await (await fetch(`${url}${list}`, { headers })).json()) as { data: Record<string, string> };
    const res = await fetch(`${url}/api/preview/serve?path=${encodeURIComponent(files.data[id]!)}`, { headers });
    const policy = res.headers.get("content-security-policy");
    if (!policy) throw new Error("the engine sent no content policy");
    writeFileSync(join(PAGES, `${name}-frame.html`), (await res.text()).replace(/<head[^>]*>/i, (h) => `${h}<meta http-equiv="Content-Security-Policy" content="${policy.replaceAll('"', "&quot;")}">`));
  }
}
