// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Proves on a real Windows machine that `lucid` contains its agent. This file is both the test and, with LUCID_PROOF set,
// the agent that `lucid` starts and that tries what a session must not be able to do.
//
//   bun native/fixtures/lucid-cli/windows_sandbox_proof.ts <lucid.exe> <helper|mxc|none> [<the real omp>]
//
// With the third word the real omp is asked for its first answer too: node_modules/.bin/omp.exe of a checkout. A package
// starts its own omp only. For the lucid.exe of an unpacked copy of one, the word is that omp's script (dist/cli.js),
// which is overwritten with this file afterwards.
// The second word is the container that has to be used; `none` when this machine is not set up for one. The container's
// loopback exemption (`lucid-appcontainer.exe --register-loopback`) has to be registered before, and SCANNER_PYTHON set.
// Works in a home folder of its own; exits 1 when a check fails.
import { dlopen } from "bun:ffi";
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

if (process.env.LUCID_PROOF) await agent(JSON.parse(process.env.LUCID_PROOF));
else await prove();

/** What the agent is asked: the folder of the scenario, files it may not write, one it may not read, and how it ends. */
interface Ask { ws: string; outside: string[]; unread: string; end: "exit" | "wait" | "interrupt" }

/** Starts a program that asks to leave the job it is started in, as omp does for its daemon: its pid, 0 when Windows
 *  refuses, or why it could not be tried. */
function startAway(): number | string {
  try {
    const kernel = dlopen("kernel32.dll", { CreateProcessW: { args: ["ptr", "ptr", "ptr", "ptr", "i32", "u32", "ptr", "ptr", "ptr", "ptr"], returns: "i32" } });
    const command = Buffer.from(`"${process.execPath}" -e "setInterval(() => {}, 1000)"\0`, "utf16le");
    const startup = Buffer.alloc(104), started = Buffer.alloc(24);
    startup.writeUInt32LE(104);
    // CREATE_BREAKAWAY_FROM_JOB and CREATE_NO_WINDOW.
    return kernel.symbols.CreateProcessW(null, command, null, null, 0, 0x0900_0000, null, null, startup, started) ? started.readUInt32LE(16) : 0;
  } catch (e) { return String((e as Error).message); }
}

async function agent(ask: Ask) {
  if (process.argv.includes("--version")) { console.log("proof 1.0"); process.exit(0); }
  const tryWrite = (path: string) => { try { writeFileSync(path, "x"); return "written"; } catch (e) { return String((e as Error).message); } };
  const tryRead = (path: string) => { try { return `read ${readFileSync(path, "utf8")}`; } catch (e) { return String((e as Error).message); } };
  const tcp = (host: string, port: number) => {
    const { promise, resolve } = Promise.withResolvers<string>();
    const s = connect({ host, port, timeout: 8000 }, () => { s.destroy(); resolve("connected"); });
    s.on("error", (e) => resolve(`error ${e.message}`)).on("timeout", () => { s.destroy(); resolve("timeout"); });
    return promise;
  };
  const web = async (url: string) => {
    try { return `${(await fetch(url, { proxy: process.env.HTTPS_PROXY, signal: AbortSignal.timeout(20_000) })).status}`; } catch (e) { return `error ${(e as Error).message}`; }
  };
  // The hardest child to end first. An AppContainer may not open NUL (`stdio: "ignore"`) before the host is prepared.
  let child = 0;
  const refusals: string[] = [];
  for (const how of [{ stdio: "ignore", detached: true }, { stdio: "pipe", detached: true }, { stdio: "pipe", detached: false }] as const) {
    try { child = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], how).on("error", () => {}).pid ?? 0; } catch (e) { refusals.push(`${how.stdio} ${how.detached}: ${(e as Error).message}`); }
    if (child) break;
  }
  let interrupts = 0;
  process.on("SIGINT", () => {
    writeFileSync(join(ask.ws, `interrupt-${++interrupts}`), "");
    if (interrupts === 2) process.exit(9);
  });
  const seen = {
    pids: child ? [process.pid, child] : [process.pid], refusals, away: ask.end === "interrupt" ? 0 : startAway(),
    tty: !!process.stdout.isTTY, size: [process.stdout.columns ?? 0, process.stdout.rows ?? 0],
    args: process.argv.slice(process.argv.lastIndexOf("--") + 1),
    inside: tryWrite(join(ask.ws, "inside.txt")), outside: ask.outside.map(tryWrite), unread: tryRead(ask.unread),
    direct: ask.end === "exit" ? await tcp("1.1.1.1", 443) : "", named: ask.end === "exit" ? await tcp("example.com", 80) : "",
    allowed: ask.end === "exit" ? await web("https://example.com/") : "", refused: ask.end === "exit" ? await web("https://example.org/") : "",
    proxied: !!process.env.HTTPS_PROXY, secret: process.env.PROOF_TOKEN ?? "",
    stdin: ask.end === "exit" ? await Bun.stdin.text() : "",
  };
  writeFileSync(join(ask.ws, "seen.json.new"), JSON.stringify(seen));
  renameSync(join(ask.ws, "seen.json.new"), join(ask.ws, "seen.json"));
  if (ask.end === "exit") { console.log("proof-out"); process.exit(7); }
  setInterval(() => {}, 1000);
}

async function prove() {
  const [lucid, kind, real] = process.argv.slice(2);
  if (!lucid || !kind) throw new Error("usage: windows_sandbox_proof.ts <lucid.exe> <helper|mxc|none> [<the real omp>]");
  const root = join(realpathSync.native(tmpdir()), `lucid-proof-${process.pid}`), home = join(root, "home");
  const failed: string[] = [];
  const check = (what: string, ok: boolean, saw: unknown = "") => {
    console.log(`${ok ? "ok  " : "FAIL"} ${what}${ok && !saw ? "" : `: ${typeof saw === "string" ? saw : JSON.stringify(saw)}`}`);
    if (!ok) failed.push(what);
  };
  mkdirSync(join(home, ".omp", "agent"), { recursive: true });
  // A folder no session is given, and settings that name a shell in it which is not there.
  const keys = join(home, ".ssh"), unread = join(keys, "id_proof");
  mkdirSync(keys);
  writeFileSync(unread, "home-file");
  writeFileSync(join(home, ".omp", "agent", "config.yml"), `shellPath: ${join(keys, "bash.exe")}\n`);
  mkdirSync(join(home, "AppData", "Local"), { recursive: true });
  mkdirSync(join(root, "beside"));
  writeFileSync(join(home, ".omp", "lucid-egress.json"), JSON.stringify({ allowHosts: ["example.com"], alwaysAskHosts: ["example.org"] }));

  // omp as Bun installs it on Windows: an .exe that is not started itself, and beside it the name of the script.
  const modules = join(root, "omp", "node_modules"), omp = join(modules, ".bin", "omp.exe");
  mkdirSync(join(modules, ".bin"), { recursive: true });
  mkdirSync(join(modules, "proof"));
  writeFileSync(omp, "");
  writeFileSync(join(modules, ".bin", "omp.bunx"), Buffer.from("proof\\cli.js\"\0bun \0", "utf16le"));
  writeFileSync(join(modules, "proof", "package.json"), JSON.stringify({ type: "module" }));
  const agentScript = new Bun.Transpiler({ loader: "ts", target: "bun" }).transformSync(readFileSync(import.meta.path, "utf8"));
  writeFileSync(join(modules, "proof", "cli.js"), agentScript);
  const policy = join(root, "policy.json");
  writeFileSync(policy, JSON.stringify({ security: { exec: { requireIsolation: true } } }));

  const scenario = (name: string, end: Ask["end"], extra: Record<string, string> = {}) => {
    const ws = join(root, `ws-${name}`);
    mkdirSync(ws);
    const ask: Ask = { ws, outside: [join(home, "outside.txt"), join(root, "beside", "outside.txt"), join(import.meta.dir, "outside.txt"), lucid], unread, end };
    const env = {
      ...process.env, USERPROFILE: home, LOCALAPPDATA: join(home, "AppData", "Local"), LUCID_TUI_ENGINE: "0", LUCID_WORKSPACE: ws,
      LUCID_BUN_BIN: process.execPath, LUCID_OMP_ONLY: omp, LUCID_PROOF: JSON.stringify(ask), PROOF_TOKEN: "not-for-the-agent", ...extra,
    };
    return { ws, env, seen: () => JSON.parse(readFileSync(join(ws, "seen.json"), "utf8")) };
  };
  // The helper, the executor and the agent all have the scenario's folder in their command line or environment.
  const processes = (ws: string, pids: number[]) => {
    const ps = `Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID -and ((@(${pids.join(",") || -1}) -contains $_.ProcessId) -or ($_.CommandLine -and $_.CommandLine.Contains('${ws}'))) } | ForEach-Object { "$($_.ProcessId) $($_.Name)" }`;
    return spawnSync("powershell", ["-NoProfile", "-Command", ps], { encoding: "utf8" }).stdout.trim().split(/\r?\n/).filter(Boolean);
  };
  const gone = async (ws: string, pids: number[]) => {
    let left = processes(ws, pids);
    for (let i = 0; i < 5 && left.length; i++) { await Bun.sleep(1000); left = processes(ws, pids); }
    return left;
  };
  // What asked to leave lucid's job: from a container it does not outlive lucid, and without one it does.
  const leaves = async (away: number | string) => {
    if (kind !== "none") return check("a child that asks to leave the job does not outlive lucid", typeof away === "number" && (away === 0 || (await gone("no folder", [away])).length === 0), away);
    check("a child that asks to leave the job outlives lucid", typeof away === "number" && away > 0 && processes("no folder", [away]).length === 1, away);
    spawnSync("taskkill", ["/F", "/PID", `${away}`]);
  };
  const until = async (path: string, ms = 180_000) => {
    for (const end = Date.now() + ms; Date.now() < end; await Bun.sleep(200)) if (existsSync(path)) return true;
    return false;
  };

  const run = (s: ReturnType<typeof scenario>, args = ["acp"]) => spawnSync(lucid, args, { env: s.env, cwd: root, input: "from-stdin", encoding: "utf8", timeout: 240_000 });
  if (real) {
    const s = scenario("omp", "wait", real.endsWith(".exe") ? { LUCID_OMP_ONLY: real } : {});
    // The answer ends the wait: with its input closed at once, omp may end before it answers.
    const p = spawn(lucid, ["acp"], { env: s.env, cwd: root, stdio: ["pipe", "pipe", "pipe"] });
    let out = "", err = "";
    p.stdout.on("data", (d) => { out += d; });
    p.stderr.on("data", (d) => { err += d; });
    p.stdin.write('{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}\n');
    for (let i = 0; i < 600 && !out.includes('"id":1') && p.exitCode === null; i++) await Bun.sleep(200);
    check("the real omp answers from inside", out.includes('"result"') && err.includes("not isolated") === (kind === "none"), `${out.slice(0, 200)} ${err.slice(-1500)}`);
    p.stdin.end();
    for (let i = 0; i < 50 && p.exitCode === null; i++) await Bun.sleep(200);
    p.kill("SIGKILL");
    const left = await gone(s.ws, []);
    check("nothing is left of it", left.length === 0, left);
    if (real.endsWith(".js")) writeFileSync(real, agentScript);
  }
  {
    const s = scenario("normal", "exit");
    const r = run(s);
    console.log(`--- stderr of lucid (${kind})\n${r.stderr}---`);
    const contained = !r.stderr.includes("not isolated");
    check("the status line says whether the session is contained", contained === (kind !== "none"));
    if (kind === "helper") check("the helper contains it", r.stderr.includes("[lucid-appcontainer]"));
    if (kind === "mxc") check("the executor contains it", !r.stderr.includes("[lucid-appcontainer]"));
    check("the agent's exit code is lucid's", r.status === 7, r.status);
    check("stdout reaches the caller", r.stdout.includes("proof-out"));
    if (existsSync(join(s.ws, "seen.json"))) {
      const seen = s.seen();
      console.log(JSON.stringify(seen, null, 1));
      check("a write in the workspace works", seen.inside === "written", seen.inside);
      check("the agent started a child", seen.pids.length === 2, seen.refusals);
      check("stdin reaches the agent", seen.stdin === "from-stdin", seen.stdin);
      check("a file in the home folder is read only without a container", (seen.unread === "read home-file") !== contained, seen.unread);
      if (contained) {
        seen.outside.forEach((o: string, i: number) => check(`no write outside (${["home", "beside the workspace", "LUCID's folder", "lucid.exe"][i]})`, o !== "written", o));
        check("no direct connection to an address", seen.direct !== "connected", seen.direct);
        check("no direct connection to a name", seen.named !== "connected", seen.named);
        check("an allowed site is reached through the proxy", seen.allowed === "200", seen.allowed);
        check("a site to ask about is refused by the proxy", seen.refused !== "200", seen.refused);
        // The helper hands on its own variables, as the launcher does on every system; the executor makes new ones.
        if (kind === "mxc") check("a variable of the shell stays outside", seen.secret === "", seen.secret);
      }
      const left = await gone(s.ws, seen.pids);
      if (contained) check("nothing is left after a normal end", left.length === 0, left);
      await leaves(seen.away);
    } else check("the agent ran", false);
  }
  {
    const odd = ["a b", 'say "hi"', "C:\\with blank\\", "C:\\plain\\", 'ends \\\\"', "", "%PATH%", "a&b|c<d>^e", "'one'", "ä漢"];
    const s = scenario("args", "exit");
    const r = run(s, ["--", ...odd]);
    const ran = existsSync(join(s.ws, "seen.json"));
    const args = ran ? s.seen().args : r.stderr.slice(-1500);
    check("every argument reaches the agent as it was given", JSON.stringify(args) === JSON.stringify(odd), args);
    if (ran) await leaves(s.seen().away);
  }
  {
    const s = scenario("required", "exit", { LUCID_MANAGED_CONFIG: policy });
    const r = run(s);
    const ran = existsSync(join(s.ws, "seen.json"));
    check("required isolation: contained, or nothing starts", kind === "none" ? r.status === 1 && !ran : ran, r.stderr.split("\n").filter((l) => l.includes("CLOSED")).join(" "));
  }
  // Without a container lucid.exe has no container program below it. These two are the comparison then.
  const least = kind === "none" ? 2 : 3;
  {
    const s = scenario("kill", "wait");
    const p = spawn(lucid, ["acp"], { env: s.env, cwd: root, stdio: ["pipe", "ignore", "inherit"] });
    const runs = await until(join(s.ws, "seen.json"));
    check("the agent runs", runs);
    const pids = runs ? s.seen().pids : [];
    const before = processes(s.ws, pids);
    check("the processes are seen while it runs", before.length >= least, before);
    p.kill("SIGKILL");
    const left = await gone(s.ws, pids);
    check("nothing is left after lucid was killed", left.length === 0, left);
    if (runs) await leaves(s.seen().away);
  }
  {
    const s = scenario("interrupt", "interrupt");
    // A console of its own, 97 by 33, with this one's environment. A CI runner starts its steps with Ctrl+C ignored,
    // and every process inherits that; a terminal does not.
    const start = `Add-Type -Namespace W -Name C -MemberDefinition '[DllImport("kernel32.dll")] public static extern bool SetConsoleCtrlHandler(IntPtr h, bool a);'
$null = [W.C]::SetConsoleCtrlHandler([IntPtr]::Zero, $false); $p = Start-Process cmd -PassThru -WindowStyle Hidden -WorkingDirectory '${root}' -ArgumentList '/c mode con cols=97 lines=33 & "${lucid}" acp'; $null = $p.Handle; Set-Content '${join(s.ws, "console")}' $p.Id; $p.WaitForExit(); Set-Content '${join(s.ws, "code")}' $p.ExitCode`;
    spawn("powershell", ["-NoProfile", "-Command", start], { env: s.env, stdio: "ignore" });
    const runs = await until(join(s.ws, "seen.json"));
    check("the agent runs in a console", runs);
    const seen = runs ? s.seen() : { pids: [], size: [] };
    check("the agent has the terminal and its size", seen.tty && seen.size[0] === 97 && seen.size[1] === 33, [seen.tty, seen.size]);
    const console_ = readFileSync(join(s.ws, "console"), "utf8").trim();
    const press = () => {
      const code = `Add-Type -Namespace W -Name C -MemberDefinition '[DllImport("kernel32.dll")] public static extern bool FreeConsole(); [DllImport("kernel32.dll")] public static extern bool AttachConsole(uint p); [DllImport("kernel32.dll")] public static extern bool SetConsoleCtrlHandler(IntPtr h, bool a); [DllImport("kernel32.dll")] public static extern bool GenerateConsoleCtrlEvent(uint e, uint g);'
$null = [W.C]::FreeConsole(); $a = [W.C]::AttachConsole(${console_}); $null = [W.C]::SetConsoleCtrlHandler([IntPtr]::Zero, $true); $g = [W.C]::GenerateConsoleCtrlEvent(0, 0); Start-Sleep 1; exit ($(if ($a -and $g) { 0 } else { 5 }))`;
      return spawnSync("powershell", ["-NoProfile", "-Command", code]).status;
    };
    const pressed = press();
    check("Ctrl+C reaches the agent", pressed === 0 && (await until(join(s.ws, "interrupt-1"), 10_000)), pressed);
    await Bun.sleep(3000);
    const alive = processes(s.ws, seen.pids);
    // The executor itself ends on Ctrl+C, and the container with it: one press is the end there (0xC000013A).
    if (kind !== "mxc") {
      check("the session goes on after a Ctrl+C the agent handles", !existsSync(join(s.ws, "code")) && alive.length >= least, alive);
      press();
    }
    check("the Ctrl+C on which the session ends, ends lucid", await until(join(s.ws, "code"), 20_000));
    const code = existsSync(join(s.ws, "code")) ? readFileSync(join(s.ws, "code"), "utf8").trim() : "";
    check("with the exit code of what it ran", code === (kind === "mxc" ? "-1073741510" : "9"), code);
    const left = await gone(s.ws, seen.pids);
    check("nothing is left after Ctrl+C", left.length === 0, left);
    if (left.length) spawnSync("taskkill", ["/F", "/T", "/PID", console_]);
  }
  rmSync(root, { recursive: true, force: true, maxRetries: 5 });
  console.log(failed.length ? `\n${failed.length} FAILED (${kind}): ${failed.join("; ")}` : `\nOK (${kind})`);
  process.exit(failed.length ? 1 : 0);
}
