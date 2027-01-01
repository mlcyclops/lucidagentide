// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group browser-relay with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): the Rust program runs the install of a made-up omp, points the host at LUCID's gated launcher,
// repairs it at a start, and refuses what the engine refuses. The same requests are then asked of the engine alone and
// the answers and files compared. Everything lies below a temporary home; the made-up omp starts no browser. POSIX only.
// Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_browser_relay.ts BINARY'

import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

process.env.DBUS_SESSION_BUS_ADDRESS = "unix:path=/nonexistent"; // no keyring of this computer
delete process.env.XDG_CONFIG_HOME; // the host's manifests must land in the temporary home

const ID = "abcdefghijklmnop";
/** What `omp browser-relay install` leaves, and one way it fails. Each run is noted in `trace`. */
const fakeOmp = (trace: string): string => `
if (process.argv.includes("browser-relay")) {
  const { appendFileSync, mkdirSync, writeFileSync } = require("node:fs"), { join } = require("node:path"), { createHash } = require("node:crypto");
  appendFileSync(${JSON.stringify(trace)}, process.argv.slice(2).join(" ") + "\\n");
  const dir = process.argv[process.argv.indexOf("--dir") + 1], home = process.env.HOME;
  console.log("installing a made-up relay");
  if (dir.endsWith("/fails")) { console.error("no disk"); process.exit(3); }
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "manifest.json"), '{"manifest_version":3}');
  const host = join(home, ".omp", "browser-relay", "native-host");
  mkdirSync(join(host, ".."), { recursive: true });
  writeFileSync(host, "#!/bin/sh\\nexec '" + process.argv[1] + "' 'browser-relay' 'native-host'\\n", { mode: 0o755 });
  const id = [...createHash("sha256").update(dir).digest("hex").slice(0, 32)].map((c) => "${ID}"[parseInt(c, 16)]).join("");
  for (const browser of ["google-chrome", "chromium"]) {
    const at = join(home, ".config", browser, "NativeMessagingHosts");
    mkdirSync(at, { recursive: true });
    writeFileSync(join(at, "sh.omp.browser.json"), JSON.stringify({ name: "sh.omp.browser", path: host, allowed_origins: ["chrome-extension://" + id + "/"] }));
  }
  process.exit(0);
}`;

let trace = "";
const L = await lucid((root) => fakeOmp((trace = join(root, "relay-trace"))));
const { home, port, reply } = L;

interface Status { state: string; launcherGated: boolean | null; manifestPath: string | null; launcherPath: string | null }
interface Installed { ok: boolean; how: string | null; message: string; status: Status }
const UI = "ui".padEnd(64, "0");
const STATUS = "/api/browser-relay/status", INSTALL = "/api/browser-relay/install";

/** Who asks. Only the first two may be answered. */
const CALLERS: [string, Record<string, string>, string][] = [
  ["the app", { "x-lucid-token": UI }, ""],
  ["the app's own page", { "x-lucid-token": UI, origin: `http://127.0.0.1:${port}` }, ""],
  ["nobody", {}, ""],
  ["a wrong token", { "x-lucid-token": "x".repeat(64) }, ""],
  ["the token in the address", {}, `?t=${UI}`],
  ["another page", { "x-lucid-token": UI, origin: "https://evil.example" }, ""],
  ["another host name", { "x-lucid-token": UI, host: "evil.example" }, ""],
  ["the agent", { "x-lucid-agent-token": "y".repeat(64) }, ""],
  ["a guest", { authorization: `Bearer ${"z".repeat(64)}` }, ""],
];

async function told(method: string, path: string, headers: Record<string, string>, body?: string): Promise<string> {
  const r = await fetch(`http://127.0.0.1:${port}${path}`, { method, body, headers: { "content-type": "application/json", ...headers }, signal: AbortSignal.timeout(60_000) });
  // `json()` and `Response.json` write the same type with and without a space.
  return `${r.status} ${r.headers.get("content-type")?.replaceAll(" ", "")} ${r.headers.get("cache-control")} ${await r.text()}`;
}

/** What each caller is told. The install asked for names a relative folder, so no run changes anything. */
async function callers(): Promise<string[]> {
  const out: string[] = [];
  for (const [who, headers, query] of CALLERS) {
    for (const [method, path, body] of [["GET", STATUS], ["POST", STATUS], ["POST", INSTALL, '{"extensionDir":"made/up"}'], ["GET", INSTALL]] as const) {
      out.push(`${who}: ${method} ${path} ${await told(method, path + query, headers, body)}`);
    }
  }
  return out;
}

/** Odd bodies, refusals and a failing omp. */
async function refusals(): Promise<string[]> {
  const out: string[] = [];
  const bodies = [
    "", "no json", "null", '{"extensionDir":"relative"}', '{"extensionDir":"  ./x  ","loadIntoChrome":true}',
    JSON.stringify({ extensionDir: ` ${join(home, "fails")} `, loadIntoChrome: "true" }),
  ];
  for (const body of bodies) out.push(`${body} ${await told("POST", INSTALL, { "x-lucid-token": UI }, body)}`);
  return out;
}

/** Every file of the host below the home, with its mode and text. */
function files(): string[] {
  const out: string[] = [];
  const walk = (dir: string): void => {
    for (const name of existsSync(dir) ? readdirSync(dir).sort() : []) {
      const path = join(dir, name), at = statSync(path);
      if (at.isDirectory()) walk(path);
      else out.push(`${path.slice(home.length)} ${(at.mode & 0o777).toString(8)} ${readFileSync(path, "utf8")}`);
    }
  };
  for (const dir of [join(home, ".omp", "browser-relay"), join(home, ".config")]) walk(dir);
  return out;
}

const ran = (): string[] => (existsSync(trace) ? readFileSync(trace, "utf8").split("\n").filter(Boolean) : []);
const different = (a: string[], b: string[]): string[] => a.flatMap((line, i) => (line === b[i] ? [] : [`rust: ${line} | typescript: ${b[i]}`]));

/** One round of the group's life, by whichever program owns it: install, repair at a start, a read-only folder. */
async function round(by: "rust" | "typescript"): Promise<{ answers: unknown[]; files: string[][] }> {
  const to: Record<string, "typescript"> = by === "rust" ? {} : { "browser-relay": "typescript" };
  rmSync(join(home, ".omp", "browser-relay"), { recursive: true, force: true });
  rmSync(join(home, ".config"), { recursive: true, force: true });
  rmSync(trace, { force: true });
  const answers: unknown[] = [], seen: string[][] = [];
  const note = (data: unknown): void => { answers.push(data); seen.push(files()); };
  let door = await L.start(to);
  const status = () => reply<Status>(STATUS);
  const install = (body: object) => reply<Installed>(INSTALL, "POST", body);

  const fresh = await status();
  check(`${by}: nothing is registered`, fresh.by === by && fresh.data.state === "unregistered", fresh);
  note(fresh.data);

  const done = await install({});
  check(`${by}: installs`, done.by === by && done.data.ok && done.data.how === "omp" && done.data.status.state === "ready" && done.data.status.launcherGated === true, done);
  // Only then may an install ask omp to load the extension: it is the made-up one that runs.
  check(`${by}: the made-up omp ran, without a browser`, ran().length === 1 && ran()[0]!.startsWith("browser-relay install --no-chrome --dir "), ran());
  note(done.data);
  note((await install({ loadIntoChrome: true })).data);
  check(`${by}: asks for the browser when told to`, ran()[1]!.startsWith("browser-relay install --dir "), ran());
  note(ran());

  // omp points the manifests at its own launcher, as its first start of a new version does.
  const omps = join(home, ".omp", "browser-relay", "native-host");
  writeFileSync(omps, "#!/bin/sh\nexec '/made/up/omp' 'browser-relay' 'native-host'\n", { mode: 0o755 });
  const config = join(home, ".config");
  for (const name of new Bun.Glob("**/sh.omp.browser.json").scanSync(config)) {
    writeFileSync(join(config, name), readFileSync(join(config, name), "utf8").replace("/lucid/native-host", "/native-host"));
  }
  rmSync(join(config, "google-chrome"), { recursive: true });
  const broken = await status();
  check(`${by}: a host that skips the gate needs repair`, broken.data.state === "needs-repair" && broken.data.launcherGated === false, broken.data);
  note(broken.data);
  await L.stop(door);

  door = await L.start(to);
  await until("the repair", async () => (await status()).data.state === "ready");
  await until("its log", async () => L.log().includes("[browser-relay] registered: The Chrome browser relay is installed."));
  check(`${by}: repairs it at its start`, ran().length === 3, ran());
  note((await status()).data);

  // A folder that cannot be written in (below a file: a closed folder does not stop the root of `unshare -r`): the
  // host alone is registered.
  writeFileSync(join(home, "admin"), "");
  const admin = join(home, "admin", "extension");
  const only = await install({ extensionDir: admin });
  check(`${by}: a folder that cannot be written in gets the host only`, only.by === by && only.data.how === "host-only" && ran().length === 3, only.data);
  note(only.data);
  rmSync(join(home, "admin"));
  await L.stop(door);
  return { answers, files: seen };
}

await L.run(async () => {
  const ours = await round("rust");
  const theirs = await round("typescript");
  ours.answers.forEach((answer, i) => {
    check(`answer ${i} is the same`, Bun.deepEquals(answer, theirs.answers[i], true), { rust: answer, typescript: theirs.answers[i] });
    check(`files after answer ${i} are the same`, different(ours.files[i]!, theirs.files[i]!).length === 0 && ours.files[i]!.length === theirs.files[i]!.length, different(ours.files[i]!, theirs.files[i]!));
  });

  const door = await L.start();
  const owner = async () => (await reply<Status>(STATUS)).by;
  const mine = { callers: await callers(), refusals: await refusals(), files: files() };
  check("Rust answers", (await owner()) === "rust");
  const strangers = mine.callers.filter((l) => /^(nobody|a wrong token|the token in the address|the agent|a guest):/.test(l));
  check("no stranger is answered", strangers.length === 20 && strangers.every((l) => / 403 /.test(l)), strangers);
  check("the app is answered", mine.callers.filter((l) => l.startsWith("the app") && l.includes("status")).every((l) => / 200 /.test(l)), mine.callers);
  check("an omp that fails is said", mine.refusals.at(-1)!.includes("omp could not install the browser relay (exit 3)."), mine.refusals.at(-1));

  await L.give(door, { "browser-relay": "typescript" });
  await until("the engine's group", async () => (await owner()) === "typescript");
  const engine = { callers: await callers(), refusals: await refusals(), files: files() };
  check("each caller is told the same", different(mine.callers, engine.callers).length === 0, different(mine.callers, engine.callers));
  check("each refusal is the same", different(mine.refusals, engine.refusals).length === 0, different(mine.refusals, engine.refusals));
  check("and leaves the same files", Bun.deepEquals(mine.files, engine.files, true), different(mine.files, engine.files));
  await L.stop(door);
});
