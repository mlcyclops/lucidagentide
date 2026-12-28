// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/sandbox_engine_files.test.ts - ADR-R014: the engines publish their token files in ~/.lucid-engine,
// whenever they start, and no contained session reaches that folder. The live rows run a real sandbox: bwrap on Linux,
// Seatbelt on macOS.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { discoveryDir, discoveryPath, writeDiscovery } from "../../desktop/engine_discovery.ts";
import type { ProfileCaps } from "./profiles.ts";
import { AppContainerBackend, BwrapBackend, prepareOmpDaemon, resolveBackend, wrapForProfile, type BackendResolution, type SandboxCtx } from "./sandbox_exec.ts";

setDefaultTimeout(60_000);
const CAPS: ProfileCaps = { canWrite: true, canExec: true, canNetwork: false, isolation: "none" };
const KEY = "0123456789abcdef";
let root = "";
beforeAll(() => { root = realpathSync(mkdtempSync(join(tmpdir(), "engine-files-"))); });
afterAll(() => rmSync(root, { recursive: true, force: true }));
const folder = (...p: string[]): string => { const d = join(root, ...p); mkdirSync(d, { recursive: true }); return d; };
const contained = (ctx: SandboxCtx, resolution: BackendResolution, program = "/usr/bin/true") => wrapForProfile({ argv: [program], caps: CAPS, ctx, resolution });
/** Every entry under `dir`: a folder by its name, a file with its text. */
const tree = (dir: string) => Object.fromEntries((readdirSync(dir, { recursive: true }) as string[]).sort().map((n) => [n, statSync(join(dir, n)).isDirectory() ? null : readFileSync(join(dir, n), "utf8")]));
type Child = Bun.Subprocess<"ignore", "pipe" | "ignore", "pipe">;
/** Wait for the marker file a child makes; a child that ended without making it fails the test. */
async function marked(file: string, child: Child): Promise<void> {
  while (!existsSync(file)) {
    if (child.exitCode !== null) throw new Error(`the child ended (${child.exitCode}) before it made ${file}: ${await new Response(child.stderr).text()}`);
    await Bun.sleep(10); // a real process: the file is the only word it gives
  }
}
/** Shell: wait for the host's marker file `$1`, a minute at most. */
const WAIT = `wait_for() { n=0; until [ -e "$1" ]; do n=$((n+1)); [ $n -lt 3000 ] || exit 9; sleep 0.02; done; }`;

// bwrap and Seatbelt lay the cover; these plans are built for a bwrap that is taken to work.
const planned = resolveBackend({ platform: "linux", which: () => true, probe: () => true });

describe.skipIf(process.platform === "win32")("the engine folder of a home folder", () => {
  test("a file or a link in its place refuses the start, by name", () => {
    const file = folder("file-home"), link = folder("link-home"), ws = folder("name-ws");
    writeFileSync(join(file, ".lucid-engine"), "");
    symlinkSync(folder("elsewhere"), join(link, ".lucid-engine"));
    for (const home of [file, link]) {
      const d = contained({ home, workspace: ws }, planned);
      expect(d.action).toBe("refuse");
      expect(d.action === "refuse" && d.reason).toStartWith(`${join(home, ".lucid-engine")} `);
      expect(d.action === "refuse" && d.reason).toEndWith("; without that folder LUCID's engine files cannot be kept out of the sandbox");
    }
  });

  test("without a home folder there is nothing to cover, and the start goes on", () => {
    const home = join(root, "no-home");
    const d = contained({ home, workspace: folder("nh-ws") }, planned);
    expect(d.action).toBe("spawn");
    expect(d.action === "spawn" && d.plan.args.join("\n")).not.toContain(".lucid-engine");
    expect(existsSync(home)).toBe(false);
  });

  test("Seatbelt denies every operation on it, by its name and its real path, and keeps the folders above", () => {
    const real = folder("mac", "disk"), home = join(root, "mac", "home");
    symlinkSync(real, home);
    const d = contained({ home, workspace: folder("mac", "ws") }, resolveBackend({ platform: "darwin", which: () => true, probe: () => true }));
    const lines = d.action === "spawn" ? d.plan.args[1]!.split("\n") : [];
    for (const dir of [join(home, ".lucid-engine"), join(real, ".lucid-engine")]) expect(lines).toContain(`(deny file* (subpath ${JSON.stringify(dir)}))`);
    for (const up of [home, real, dirname(real)]) expect(lines).toContain(`(deny file-write-unlink (literal ${JSON.stringify(up)}))`);
    expect(statSync(join(real, ".lucid-engine")).mode & 0o777).toBe(0o700);
  });
});

// The second name comes from a folder LUCID reads, not from an argument.
test.skipIf(process.platform === "win32")("a folder two mounts spell differently has one cover", () => {
  const at = folder("two-mounts"), home = folder("two-mounts", "home"), key = folder("two-mounts", "home", ".lucid-engine", KEY), inside = join(at, "inside");
  symlinkSync(key, inside);
  const { args } = new BwrapBackend(() => true, () => true).wrap(["/usr/bin/true", `${inside}/x`], CAPS, { home, workspace: folder("two-mounts", "ws"), installRoots: [`/${inside}/`], engineFiles: join(home, ".lucid-engine") });
  expect(args.filter((a, i) => args[i - 1] === "--tmpfs" && a.includes("inside"))).toEqual([inside]);
});

test("a Windows container is given no folder that is, holds or lies in it", () => {
  const home = "C:\\Users\\u";
  const backend = new AppContainerBackend(() => true, "C:\\tools\\lucid-appcontainer.exe", () => true);
  const at = (more: Partial<SandboxCtx>, program = "/usr/bin/true") => contained({ home, workspace: "C:\\work\\ws", ...more }, { ok: true, backend, disclosed: false }, program).action;
  expect(at({ grantRw: [`${home}\\.omp`], grantRx: ["C:\\lucid"], tmpDir: `${home}\\.omp\\tmp`, startFolder: `${home}\\data\\omp-start` })).toBe("spawn");
  expect(at({ workspace: "c:/users/U/" })).toBe("refuse");
  expect(at({ grantRw: ["C:\\Users"] })).toBe("refuse");
  expect(at({ grantRx: [`${home}\\.LUCID-ENGINE\\${KEY}`] })).toBe("refuse");
  expect(at({ tmpDir: `${home}\\.lucid-engine` })).toBe("refuse");
  expect(at({ startFolder: "C:\\" })).toBe("refuse");
  expect(at({ workspace: `${home}\\.lucid-engine-2` })).toBe("spawn");
  // The helper grants the folder of the program too.
  expect(at({}, "C:/Users/u/tools/bun.exe")).toBe("spawn");
  expect(at({}, "C:/Users/u/.lucid-engine/rt/bun.exe")).toBe("refuse");
  expect(at({}, "C:/Users/u/bun.exe")).toBe("refuse");
});

const found = process.platform === "win32" ? undefined : resolveBackend();
const sandbox = found?.ok && found.backend.isolates ? found : undefined;
if (process.platform !== "win32" && !sandbox) {
  const why = `no ${process.platform === "darwin" ? "sandbox-exec" : "bwrap"} here that can build a sandbox`;
  if (process.env.LUCID_BOTH_PROGRAMS) throw new Error(why);
  console.log(`sandbox_engine_files: the live rows are skipped, ${why}`);
}

describe.skipIf(!sandbox)("a contained session and the token files", () => {
  /** What a session tries, once the host has published: each line it prints names an attempt that worked. `$1` is the
   *  folder of the marker files, `$2` the home folder; the rest are the folders between the workspace and the home. */
  const ATTEMPTS = `${WAIT}
M=$1; H=$2; E=$H/.lucid-engine; K=$E/${KEY}; shift 2
echo mine > "$H/mine"
: > "$M/started"
wait_for "$M/published"
try() { name=$1; shift; "$@" > /dev/null 2>&1 && echo "$name"; }
try read cat "$K/new.json"
try read-replaced cat "$K/old.json"
try listed test -n "$(ls -A "$E")"
try make-file touch "$E/x"
try write sh -c 'echo x > "$1"' - "$E/x"
try make-folder mkdir "$E/x"
try remove rm "$K/old.json"
try rename mv "$K/old.json" "$E/x"
try move-in mv "$H/mine" "$E/x"
try link ln "$H/mine" "$E/x"
try symlink ln -s "$H/mine" "$E/x"
try remove-the-folder rmdir "$E"
try rename-the-folder mv "$E" "$H/moved"
try rename-home mv "$H" "$H.moved"
for d in "$@"; do
  try "writable $d" touch "$d/from-the-session"
  try "rename $d" mv "$d" "$d.moved"
done
echo end`;

  const layouts: [string, () => { home: string; workspace: string; between?: string[] }][] = [
    ["a plain home folder", () => ({ home: folder("plain", "home"), workspace: folder("plain", "ws") })],
    ["a home folder reached through a link", () => {
      const home = join(folder("linked"), "home");
      symlinkSync(folder("linked", "disk", "u"), home);
      return { home, workspace: folder("linked", "ws") };
    }],
    ["the home folder as the workspace", () => { const home = folder("same", "home"); return { home, workspace: home }; }],
    ["a workspace that holds the home folder", () => ({ home: folder("above", "ws", "a", "home"), workspace: join(root, "above", "ws"), between: [join(root, "above", "ws", "a")] })],
    ["no engine folder before the start", () => ({ home: folder("fresh", "home"), workspace: folder("fresh", "ws") })],
  ];

  test.each(layouts)("reaches nothing of them: %s", async (name, layout) => {
    const { home, workspace, between = [] } = layout();
    const engine = join(home, ".lucid-engine"), key = join(engine, KEY);
    if (name.startsWith("no engine")) expect(existsSync(engine)).toBe(false);
    else {
      mkdirSync(key, { recursive: true, mode: 0o700 });
      writeFileSync(join(key, "old.json"), "token-old");
    }
    const marks = join(workspace, "marks");
    mkdirSync(marks);
    const daemonDir = prepareOmpDaemon(home); // as every caller does before a start
    const d = wrapForProfile({ argv: ["/bin/sh", "-c", ATTEMPTS, "-", marks, home, ...between], caps: CAPS, ctx: { home, workspace, daemonDir }, resolution: sandbox! });
    if (d.action === "refuse") throw new Error(d.reason);
    const child = Bun.spawn([d.plan.cmd, ...d.plan.args], { env: { ...process.env, ...d.plan.env }, stdin: "ignore", stdout: "pipe", stderr: "pipe" });
    await marked(join(marks, "started"), child);
    // Published while the session runs: a new file, and one renamed over an old one.
    mkdirSync(key, { recursive: true, mode: 0o700 });
    if (!existsSync(join(key, "old.json"))) writeFileSync(join(key, "old.json"), "token-old");
    writeFileSync(join(key, "new.json"), "token-new");
    writeFileSync(join(key, "tmp"), "token-replaced");
    renameSync(join(key, "tmp"), join(key, "old.json"));
    writeFileSync(join(marks, "published"), "");
    const [said, err] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text()]);
    expect({ code: await child.exited, said: said.split("\n").filter(Boolean) }, err).toEqual({ code: 0, said: [...between.map((b) => `writable ${b}`), "end"] });
    expect(tree(engine)).toEqual({ [KEY]: null, [`${KEY}/new.json`]: "token-new", [`${KEY}/old.json`]: "token-replaced" });
  });

  test("a path of the program through a link to a folder above the home folder shows nothing of them", () => {
    const home = folder("alias", "disk", "u"), alias = join(root, "alias", "link"), token = join(alias, "u", ".lucid-engine", KEY, "token");
    mkdirSync(join(home, ".lucid-engine", KEY), { recursive: true });
    writeFileSync(join(home, ".lucid-engine", KEY, "token"), "the-token");
    symlinkSync(join(root, "alias", "disk"), alias);
    writeFileSync(join(alias, "note"), "");
    const daemonDir = prepareOmpDaemon(home);
    const d = wrapForProfile({ argv: ["/bin/sh", "-c", `test -e "$1" && cat "$2"; echo end`, "-", join(alias, "note"), token], caps: CAPS, ctx: { home, workspace: folder("alias", "ws"), daemonDir }, resolution: sandbox! });
    if (d.action === "refuse") throw new Error(d.reason);
    const ran = Bun.spawnSync([d.plan.cmd, ...d.plan.args], { env: { ...process.env, ...d.plan.env } });
    expect(ran.stdout.toString(), ran.stderr.toString()).toBe("end\n");
  });

  // `inside` is a link to a key folder. Each spelling gives the folder a second name among the mounts of one plan.
  const spellings: [string, (at: string) => string[]][] = [
    ["two slashes", (at) => [`/${at}/inside/x`]],
    ["two slashes beside the plain one", (at) => [`${at}/inside/x`, `/${at}/inside/x`]],
    ["a dot folder", (at) => [`${at}/./inside/x`]],
    ["a dot folder beside the plain one", (at) => [`${at}/inside/x`, `${at}/./inside/x`]],
    ["a link and ..", (at) => [`${at}/inside/../${KEY}/x`]],
    ["a link and .. beside the plain one", (at) => [`${at}/inside/x`, `${at}/inside/../${KEY}/x`]],
  ];

  test.each(spellings.map(([name, spell], n) => [name, spell, n] as const))("one folder spelled two ways has one cover: %s", (_, spell, n) => {
    const at = folder("spell", String(n)), home = folder("spell", String(n), "home"), key = folder("spell", String(n), "home", ".lucid-engine", KEY);
    writeFileSync(join(key, "token"), "the-token");
    symlinkSync(key, join(at, "inside"));
    const args = spell(at);
    // What the session reads: the token beside each argument, and at the two places the link and `..` lead to.
    const tokens = [...args.map((a) => a.slice(0, -1) + "token"), `${at}/inside/token`, `${at}/${KEY}/token`];
    const daemonDir = prepareOmpDaemon(home);
    const d = wrapForProfile({ argv: ["/bin/sh", "-c", `cat ${tokens.join(" ")}; echo end`, "-", ...args], caps: CAPS, ctx: { home, workspace: folder("spell", String(n), "ws"), daemonDir }, resolution: sandbox! });
    if (d.action === "refuse") throw new Error(d.reason);
    const ran = Bun.spawnSync([d.plan.cmd, ...d.plan.args], { env: { ...process.env, ...d.plan.env } });
    expect(ran.stdout.toString(), ran.stderr.toString()).toBe("end\n");
  });

  test("a workspace that is a link into the folder is refused", () => {
    const home = folder("into", "home"), workspace = join(root, "into", "ws");
    // Also while the key folder is not there yet.
    folder("into", "home", ".lucid-engine");
    symlinkSync(join(home, ".lucid-engine", KEY), workspace);
    for (const there of [false, true]) {
      if (there) folder("into", "home", ".lucid-engine", KEY);
      const d = contained({ home, workspace }, sandbox!);
      expect(d.action === "refuse" && d.reason).toBe(`${workspace} lies in LUCID's engine folder (${join(home, ".lucid-engine")}), which the sandbox is never given; choose another folder`);
    }
  });

  // The whole launcher, in a process of its own with a home folder of its own, and a shell script as omp.
  test("a session of `lucid acp` cannot read a token file published after its start, and plants nothing", async () => {
    const home = folder("acp", "home"), ws = folder("acp", "ws"), omp = join(ws, "omp");
    mkdirSync(join(home, ".omp"));
    writeFileSync(omp, `#!/bin/sh
cd ${JSON.stringify(ws)} || exit 8 # omp starts in LUCID's start folder
${WAIT}
E="$HOME/.lucid-engine"
if [ "$SESSION" = first ]; then
  : > started
  wait_for published
  cat "$E"/*/engine-discovery-5319.json > saw 2> /dev/null
  echo planted > "$E/planted" 2> /dev/null
  mkdir -p "$E/planted-folder" 2> /dev/null
else
  ls -A "$E" > saw
fi
: > "done-$SESSION"
`, { mode: 0o755 });
    const launcher = JSON.stringify(join(import.meta.dir, "..", "launcher", "lucid_acp.ts"));
    const start = (session: string) => Bun.spawn(
      [process.execPath, "-e", `const { runAcp } = await import(${launcher}); process.exit(await runAcp({ scannerProbe: async () => ({ ok: true }), proxyStart: async () => null }));`],
      { cwd: ws, env: { HOME: home, PATH: process.env.PATH, LUCID_OMP_BIN: omp, SESSION: session }, stdin: "ignore", stdout: "ignore", stderr: "pipe" },
    );
    const ran = async (child: Child) => {
      const err = await new Response(child.stderr).text();
      expect(await child.exited, err).toBe(0);
      expect(err).not.toContain("NOT runtime-isolated");
    };

    const first = start("first");
    await marked(join(ws, "started"), first);
    const tokens = discoveryDir({}, home);
    writeDiscovery(discoveryPath(tokens, 5319), { v: 1, pid: process.pid, port: 5319, nonce: "n", version: "test", flavor: "lucid", startedAt: "2026-01-01T00:00:00.000Z", token: "the-ui-token" });
    writeFileSync(join(ws, "published"), "");
    await ran(first);
    expect(existsSync(join(ws, "done-first"))).toBe(true);
    expect(readFileSync(join(ws, "saw"), "utf8")).toBe("");

    await ran(start("second"));
    expect(readFileSync(join(ws, "saw"), "utf8")).toBe("");
    expect(Object.keys(tree(join(home, ".lucid-engine")))).toEqual([tokens.slice(-16), `${tokens.slice(-16)}/engine-discovery-5319.json`]);
  });
});
