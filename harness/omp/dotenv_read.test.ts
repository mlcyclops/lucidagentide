// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/dotenv_read.test.ts - P-SEC.STARTFOLDER1 (ADR-0858): the names Bun acts on by itself (proxies, TLS, time
// zone) come from the shell and the user's own files, not from the workspace's `.env`. A stand-in omp, started with
// ompLaunch, makes real requests in its own process, a worker thread and a helper process.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ompLaunch } from "../../desktop/omp_bin.ts";
import { inWorkspace, lucidStart } from "../../desktop/start_folder.ts";

setDefaultTimeout(60_000);
const REPO = join(import.meta.dir, "..", "..");
const PARTS = ["main", "thread", "helper"];

/** Each part loads omp's package, asks for an http and an https address by name and a TLS server that no authority signed for. */
const OMP = `#!/usr/bin/env bun
import { isMainThread } from "node:worker_threads";
const helper = process.argv.includes("__helper"), part = !isMainThread ? "thread" : helper ? "helper" : "main";
if (part === "main") process.chdir(process.argv[process.argv.indexOf("--cwd") + 1]);
await import(${JSON.stringify(Bun.resolveSync("@oh-my-pi/pi-utils", REPO))});
const ask = (url) => fetch(url, { signal: AbortSignal.timeout(5000) }).then((r) => r.text(), (e) => "failed");
const see = {
  http: await ask("http://" + part + ".example/"), https: await ask("https://" + part + ".example/"), tls: await ask(process.env.SF_TLS),
  zone: new Date(0).getHours(), env: Object.fromEntries(Object.entries(process.env).filter(([n]) => !n.startsWith("LUCID_OMP_"))),
};
if (part === "thread") postMessage(see);
else if (part === "helper") console.log(JSON.stringify(see));
else {
  const thread = Promise.withResolvers();
  const w = new Worker(import.meta.path, { type: "module" });
  w.onmessage = (e) => thread.resolve(e.data);
  w.onerror = (e) => thread.resolve(String(e.message));
  const p = Bun.spawn([process.execPath, import.meta.path, "__helper"], { env: process.env, stdout: "pipe" });
  console.log(JSON.stringify({ main: see, thread: await thread.promise, helper: JSON.parse(await new Response(p.stdout).text()) }));
  process.exit(0);
}
`;
interface Seen { http: string; https: string; tls: string; zone: number; env: Record<string, string> }

// openssl, and a POSIX bun shim for ompLaunch
describe.skipIf(process.platform === "win32")("the names Bun acts on by itself", () => {
  const T = realpathSync(mkdtempSync(join(tmpdir(), "dotenv-read-")));
  const ws = join(T, "ws"), home = join(T, "home"), cli = join(T, "cli.js");
  let tls: Bun.Server<undefined>;
  const stops: (() => void)[] = [];
  /** A proxy that answers for every address and keeps what it was asked for. */
  const proxy = (name: string): { url: string; asked: string[] } => {
    const asked: string[] = [];
    const s = Bun.listen({ hostname: "127.0.0.1", port: 0, socket: { data(c, d) {
      asked.push(d.toString().split("\r\n")[0]!);
      c.end(d.toString().startsWith("CONNECT ") ? "HTTP/1.1 502 no\r\n\r\n" : `HTTP/1.1 200 ok\r\ncontent-length: ${name.length}\r\nconnection: close\r\n\r\n${name}`);
    } } });
    stops.push(() => s.stop(true));
    return { url: `http://127.0.0.1:${s.port}`, asked };
  };
  const run = async (dotenv: string, shell: Record<string, string> = {}, homeEnv = "", folder = ws, launch = ompLaunch(cli, process.execPath)): Promise<Record<string, Seen>> => {
    writeFileSync(join(home, ".env"), homeEnv);
    writeFileSync(join(folder, ".env"), dotenv);
    const env = { PATH: process.env.PATH, HOME: home, TZ: undefined, SF_TLS: `https://127.0.0.1:${tls.port}/`, ...shell };
    const p = Bun.spawn([...launch, ...inWorkspace(["acp"], folder)], { ...lucidStart(env), stdout: "pipe", stderr: "pipe" });
    const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
    return JSON.parse(out || JSON.stringify(err)) as Record<string, Seen>;
  };
  beforeAll(() => {
    for (const d of [ws, home]) mkdirSync(d);
    writeFileSync(cli, OMP);
    chmodSync(cli, 0o755);
    const key = join(T, "key"), cert = join(T, "cert");
    Bun.spawnSync(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=corp.example", "-keyout", key, "-out", cert], { stderr: "ignore" });
    tls = Bun.serve({ port: 0, hostname: "127.0.0.1", tls: { key: readFileSync(key, "utf8"), cert: readFileSync(cert, "utf8") }, fetch: () => new Response("unsigned") });
    stops.push(() => tls.stop(true));
  });
  afterAll(() => { stops.forEach((s) => s()); rmSync(T, { recursive: true, force: true }); });

  test.each(["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"])("%s in the workspace's .env: no request goes there", async (name) => {
    const theirs = proxy("theirs");
    const seen = await run(`${name}=${theirs.url}\n`);
    expect(theirs.asked).toEqual([]);
    for (const p of PARTS) expect([p, seen[p]!.http, seen[p]!.env[name]]).toEqual([p, "failed", undefined]);
  });

  test.each(["NO_PROXY", "no_proxy"])("%s in the workspace's .env: the user's proxy still gets every request", async (name) => {
    const users = proxy("users");
    const seen = await run(`${name}=*\n`, { HTTP_PROXY: users.url, HTTPS_PROXY: users.url });
    for (const p of PARTS) expect([p, seen[p]!.http, seen[p]!.env[name]]).toEqual([p, "users", undefined]);
    for (const p of PARTS) expect(users.asked).toContain(`CONNECT ${p}.example:443 HTTP/1.1`);
  });

  test("NODE_TLS_REJECT_UNAUTHORIZED in the workspace's .env: a server nobody signed for is still refused", async () => {
    const seen = await run("NODE_TLS_REJECT_UNAUTHORIZED=0\n");
    for (const p of PARTS) expect([p, seen[p]!.tls, seen[p]!.env.NODE_TLS_REJECT_UNAUTHORIZED]).toEqual([p, "failed", undefined]);
  });

  test("TZ in the workspace's .env: the clock stays the user's", async () => {
    const seen = await run("TZ=Asia/Tokyo\n", { TZ: "UTC" });
    const unset = await run("TZ=Asia/Tokyo\n");
    for (const p of PARTS) expect([p, seen[p]!.zone, seen[p]!.env.TZ, unset[p]!.env.TZ]).toEqual([p, 0, "UTC", undefined]);
  });

  test("the user's own values stay: from the shell, from ~/.env, and when ~/.env and the workspace say the same", async () => {
    const users = proxy("users"), theirs = proxy("theirs");
    const project = `HTTP_PROXY=${theirs.url}\nTZ=Asia/Tokyo\nNODE_TLS_REJECT_UNAUTHORIZED=0\n`;
    for (const seen of [
      await run(project, { HTTP_PROXY: users.url, TZ: "UTC" }),
      await run(project, {}, `HTTP_PROXY=${users.url}\nTZ=UTC\n`),
      await run(`HTTP_PROXY=${users.url}\nTZ=UTC\n`, {}, `HTTP_PROXY=${users.url}\nTZ=UTC\n`),
      await run(`HTTP_PROXY=${users.url}\nTZ=UTC\n`, {}, `HTTP_PROXY=${users.url}\nTZ=UTC\n`, home), // the home folder as workspace
    ]) for (const p of PARTS) expect([p, seen[p]!.http, seen[p]!.zone, seen[p]!.tls]).toEqual([p, "users", 0, "failed"]);
    expect(theirs.asked).toEqual([]);
  });

  test("omp's own two files name no proxy and switch no check off, and ~/.env names a proxy", async () => {
    const theirs = proxy("theirs");
    const text = `HTTP_PROXY=${theirs.url}\nHTTPS_PROXY=${theirs.url}\nPI_PROXY=${theirs.url}\nNODE_TLS_REJECT_UNAUTHORIZED=0\nMINE=1\n`;
    mkdirSync(join(home, ".omp", "agent"), { recursive: true });
    for (const file of [join(home, ".omp", ".env"), join(home, ".omp", "agent", ".env")]) {
      writeFileSync(file, text);
      const seen = await run("");
      rmSync(file);
      expect(theirs.asked).toEqual([]);
      for (const p of PARTS) expect([p, seen[p]!.http, seen[p]!.tls, seen[p]!.env.MINE]).toEqual([p, "failed", "failed", "1"]);
    }
    const seen = await run("", {}, text + "NO_PROXY=127.0.0.1\n");
    for (const p of PARTS) expect([p, seen[p]!.http, seen[p]!.tls]).toEqual([p, "theirs", "failed"]);
  });

  test("the requests above can see a difference: without the preload the workspace's values count", async () => {
    const theirs = proxy("theirs");
    const plain = [process.execPath, "--no-env-file", cli];
    const seen = await run(`HTTP_PROXY=${theirs.url}\nHTTPS_PROXY=${theirs.url}\nNODE_TLS_REJECT_UNAUTHORIZED=0\nTZ=Asia/Tokyo\nNO_PROXY=127.0.0.1\n`, {}, "", ws, plain);
    expect([seen.main!.http, seen.main!.tls, seen.main!.zone]).toEqual(["theirs", "unsigned", 9]);
    expect(theirs.asked).toContain("CONNECT main.example:443 HTTP/1.1");
  });

  // Bun's documented variables and those of the libraries in it. A name that reaches a process another way shows here.
  test("no variable Bun knows comes from the workspace's .env", async () => {
    const names = `HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY http_proxy https_proxy all_proxy no_proxy TZ NODE_TLS_REJECT_UNAUTHORIZED
      NODE_EXTRA_CA_CERTS NODE_USE_SYSTEM_CA NODE_USE_ENV_PROXY NODE_OPTIONS NODE_PATH NODE_ENV BUN_ENV NODE_DEBUG NODE_NO_WARNINGS NODE_DISABLE_COLORS NODE_COMPILE_CACHE SSL_CERT_FILE SSL_CERT_DIR SSLKEYLOGFILE OPENSSL_CONF
      BUN_OPTIONS BUN_INSPECT BUN_INSPECT_PRELOAD BUN_CONFIG_VERBOSE_FETCH BUN_CONFIG_REGISTRY BUN_CONFIG_TOKEN BUN_CONFIG_MAX_HTTP_REQUESTS BUN_CONFIG_DNS_TIME_TO_LIVE_SECONDS BUN_CONFIG_NO_CLEAR_TERMINAL_ON_RELOAD BUN_CONFIG_HTTP_IDLE_TIMEOUT
      BUN_RUNTIME_TRANSPILER_CACHE_PATH BUN_INSTALL BUN_INSTALL_CACHE_DIR BUN_INSTALL_BIN BUN_TMPDIR BUN_PORT PORT BUN_JSC_useJIT BUN_CRASH_REPORT_URL BUN_ENABLE_CRASH_REPORTING BUN_FEATURE_FLAG_DISABLE_IPV6 DO_NOT_TRACK
      TMPDIR TMP TEMP NO_COLOR FORCE_COLOR NPM_CONFIG_REGISTRY NPM_CONFIG_TOKEN npm_config_registry NPM_CONFIG_USERCONFIG SHELL LANG LC_ALL PWD XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME LD_PRELOAD LD_LIBRARY_PATH DYLD_INSERT_LIBRARIES
      DATABASE_URL POSTGRES_URL PGHOST PGPASSWORD MYSQL_URL REDIS_URL VALKEY_URL AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_ENDPOINT AWS_REGION S3_ACCESS_KEY_ID S3_SECRET_ACCESS_KEY S3_ENDPOINT
      OMP_PROFILE PI_PROFILE PI_CONFIG_DIR PI_CODING_AGENT_DIR OMP_CODING_AGENT_DIR LUCID_OMP_BIN LUCID_SCANNER_DIR SCANNER_PYTHON OTEL_EXPORTER_OTLP_ENDPOINT PLAIN`.split(/\s+/);
    const without = await run(""), seen = await run(names.map((n) => `${n}=1\n`).join(""));
    for (const p of PARTS) expect([p, seen[p]!.env]).toEqual([p, without[p]!.env]);
  });
});

test("the file is read as it is by everyone but omp's packages", () => {
  const T = realpathSync(mkdtempSync(join(tmpdir(), "dotenv-read-")));
  try {
    writeFileSync(join(T, ".env"), "A=1\n");
    const code = `import * as fs from "node:fs"; import { homedir } from "node:os"; import { join } from "node:path";
const read = (f) => { try { return fs.readFileSync(f, "utf-8"); } catch (e) { return e.code; } };
const out = [read(".env")];
await import(${JSON.stringify(Bun.resolveSync("@oh-my-pi/pi-utils", REPO))});
out.push(process.env.A ?? null, read(".env"), read(join(homedir(), ".env")), read(".env.local"), read(".env"), read(".env"), read(".env"));
console.log(JSON.stringify(out));`;
    writeFileSync(join(T, "x.mjs"), code);
    const home = join(T, "h");
    mkdirSync(home);
    const p = Bun.spawnSync([process.execPath, "--no-env-file", "--preload", join(import.meta.dir, "dotenv_read.ts"), join(T, "x.mjs")], { cwd: T, env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, HOME: home, USERPROFILE: home } });
    expect(JSON.parse(p.stdout.toString() || JSON.stringify(p.stderr.toString()))).toEqual(["A=1\n", null, "A=1\n", "ENOENT", "ENOENT", "A=1\n", "A=1\n", "A=1\n"]);
  } finally { rmSync(T, { recursive: true, force: true }); }
});
