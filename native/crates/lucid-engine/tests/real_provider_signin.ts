// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group provider-sign-in with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): the Rust program runs the fake broker of harness/mcp/testing/fake_auth_broker.ts, notes why a
// sign-in failed, sets the account that landed, signs out, and refuses what the engine refuses. The same requests are
// then asked of the engine alone and the answers compared. Every identity is made up. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_provider_signin.ts BINARY'

import { Database } from "bun:sqlite";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

process.env.DBUS_SESSION_BUS_ADDRESS = "unix:path=/nonexistent"; // no keyring of this computer
delete process.env.ANTHROPIC_API_KEY;

// xai-oauth: a sign-in that starts a program of its own, which only an end of its process group ends.
const L = await lucid((root) => `
if (process.argv.includes("login") && process.argv.includes("xai-oauth")) {
  const helper = Bun.spawn(["sleep", "300"], { stdin: "ignore", stdout: "ignore", stderr: "ignore" });
  (await import("node:fs")).writeFileSync(${JSON.stringify(join(root, "pids"))}, process.pid + " " + helper.pid);
  console.log("https://example.test/xai ");
  await new Promise((r) => setTimeout(r, 300000));
}`);
const { root, data, home, port, ask, reply } = L;

interface Row { id: string; oauthId?: string; oauthActive: boolean; oauthError?: { message: string; at: number }; relogin?: { reason: string }; restoreModel?: string }
interface Auth { majors: Row[]; others: Row[] }
interface Started { started: boolean; url: string; output: string }
interface Sent { sent: boolean; reason?: string }
const UI = "ui".padEnd(64, "0");

const row = (auth: Auth, id: string): Row => [...auth.majors, ...auth.others].find((p) => p.id === id)!;
const vault = <T>(run: (db: Database) => T): T => {
  const db = new Database(join(home, ".omp", "agent", "agent.db"));
  try { db.exec("pragma busy_timeout = 2000"); return run(db); } finally { db.close(); }
};
const settings = (): Record<string, unknown> => JSON.parse(readFileSync(join(data, "gui.json"), "utf8"));

/** Who asks. Only the first may be answered. */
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

/** What each caller is told, as status and body. The sign-out names nobody, so no run changes anything. */
async function told(): Promise<string[]> {
  const out: string[] = [];
  for (const [who, headers, query] of CALLERS) {
    for (const [method, path, body] of [["GET", "/api/auth"], ["POST", "/api/auth/oauth-code", '{"oauthId":"nobody"}']] as const) {
      const r = await fetch(`http://127.0.0.1:${port}${path}${query}`, { method, body, headers: { "content-type": "application/json", ...headers }, signal: AbortSignal.timeout(60_000) });
      const text = await r.text();
      // The whole status is compared where it is answered; the providers are compared on their own.
      out.push(`${who}: ${method} ${path} ${r.status} ${r.status === 200 && path === "/api/auth" ? "" : text}`);
    }
  }
  return out;
}

/** The refusals and odd bodies, as status and body. */
async function refusals(): Promise<string[]> {
  const out: string[] = [];
  const bodies: [string, string][] = [
    ["/api/auth/oauth", '{"oauthId":"antigravity-cli"}'],
    ["/api/auth/oauth", '{"oauthId":"antigravity-cli","acceptRisk":"true"}'],
    ["/api/auth/oauth", '{"oauthId":"google-ai-ultra","acceptRisk":true}'],
    ["/api/auth/oauth", "null"],
    ["/api/auth/oauth", "no json"],
    ["/api/auth/oauth-code", '{"oauthId":7,"code":"x"}'],
    ["/api/auth/oauth-code", "{}"],
    ["/api/auth/oauth-code", "null"],
    ["/api/auth/logout", "null"],
    ["/api/auth/logout", "no json"],
  ];
  for (const [path, body] of bodies) {
    const r = await fetch(`http://127.0.0.1:${port}${path}`, { method: "POST", body, headers: { "x-lucid-token": UI, "content-type": "application/json" }, signal: AbortSignal.timeout(60_000) });
    out.push(`${path} ${body} ${r.status} ${await r.text()}`);
  }
  return out;
}

const different = (a: string[], b: string[]): string[] => a.flatMap((line, i) => (line === b[i] ? [] : [`rust: ${line} | typescript: ${b[i]}`]));

await L.run(async () => {
  mkdirSync(join(home, ".omp", "agent"), { recursive: true });
  vault((db) => {
    db.exec("create table auth_credentials (id integer primary key autoincrement, provider text not null, credential_type text not null, data text not null default '{}', disabled_cause text, identity_key text, created_at integer not null default 0, updated_at integer not null default 0)");
    db.exec("insert into auth_credentials (provider, credential_type, identity_key) values ('openai-codex', 'oauth', 'email:made-up@example.test')");
  });
  const door = await L.start();
  const auth = () => reply<Auth>("/api/auth");
  const anthropic = async () => row((await auth()).data, "anthropic");

  const first = await auth();
  check("Rust says who is signed in", first.by === "rust" && row(first.data, "openai").oauthActive && !row(first.data, "anthropic").oauthActive, first.by);

  const login = () => reply<Started>("/api/auth/oauth", "POST", { oauthId: "anthropic" });
  const code = (text: string) => reply<Sent>("/api/auth/oauth-code", "POST", { oauthId: "anthropic", code: text });
  const page = "http://127.0.0.1:9/lucid-qa-oauth?provider=anthropic";
  const began = await login();
  check("Rust starts the broker and gives its page", began.by === "rust" && began.data.started && began.data.url === page && began.data.output.startsWith("Open this URL"), began);
  check("the code goes to it", (await code("  not-the-code  ")).data.sent);
  const failed = await until("why it failed", async () => (await anthropic()).oauthError);
  check("the failure is shown", /invalid_grant|code was rejected/.test(failed.message) && failed.at > 0, failed);
  await until("the broker is gone", async () => !(await code("x")).data.sent);
  check("no broker, no code", (await code("x")).data.reason === "no broker running for anthropic");

  await login();
  await code("land email:new@example.test");
  const landed = await until("the sign-in", async () => ((await anthropic()).oauthActive ? anthropic() : null));
  check("a landed sign-in clears the failure", !landed.oauthError, landed);
  await until("the account", async () => (settings().activeAccount as Record<string, string> | undefined)?.anthropic === "oauth:email:new@example.test");
  check("and is the active account", true);

  vault((db) => db.exec("update auth_credentials set disabled_cause = 'oauth refresh failed: invalid_grant' where provider = 'openai-codex'"));
  const lost = await auth();
  check("a lost sign-in asks to sign in again", lost.by === "rust" && row(lost.data, "openai").relogin?.reason === "expired", row(lost.data, "openai"));

  const risk = await (await ask("POST", "/api/auth/oauth", { oauthId: "antigravity-cli" })).json() as { ok: boolean; error: string };
  check("a risk-gated sign-in needs the acceptance", !risk.ok && risk.error.includes("acceptance"), risk);
  writeFileSync(join(data, "gui.json"), JSON.stringify({ ...settings(), asksageOnly: true }));

  const ours = { providers: (await auth()).data, callers: await told(), refusals: await refusals() };
  check("lockdown refuses the Ultra plan", ours.refusals.some((l) => l.includes("google-ai-ultra") && l.includes("CUI lockdown is on")), ours.refusals[2]);
  const strangers = ours.callers.filter((l) => /^(nobody|a wrong token|the token in the address|the agent|a guest):/.test(l));
  check("no stranger is answered", strangers.length === 10 && strangers.every((l) => / 403 /.test(l)), strangers);
  check("the app is answered", ours.callers.filter((l) => l.startsWith("the app")).every((l) => / 200 /.test(l)), ours.callers);

  await L.give(door, { "provider-sign-in": "typescript" });
  await until("the engine's group", async () => (await auth()).by === "typescript");
  const theirs = { providers: (await auth()).data, callers: await told(), refusals: await refusals() };
  check("the engine shows the same providers", Bun.deepEquals(ours.providers, theirs.providers, true), { rust: ours.providers, typescript: theirs.providers });
  check("each caller is told the same", different(ours.callers, theirs.callers).length === 0, different(ours.callers, theirs.callers));
  check("each refusal is the same", different(ours.refusals, theirs.refusals).length === 0, different(ours.refusals, theirs.refusals));

  await L.give(door, {});
  await until("Rust again", async () => (await auth()).by === "rust");
  const out = await reply<Auth>("/api/auth/logout", "POST", { oauthId: "anthropic" });
  check("Rust signs out", out.by === "rust" && !row(out.data, "anthropic").oauthActive && !row(out.data, "anthropic").relogin, row(out.data, "anthropic"));
  check("the credential is gone", vault((db) => db.query("select count(*) as n from auth_credentials where provider = 'anthropic'").get() as { n: number }).n === 0);

  // A sign-out while the providers are asked for again and again stays a sign-out.
  let wrong = 0;
  for (let i = 0; i < 25; i++) {
    vault((db) => { db.exec("delete from auth_credentials where provider = 'anthropic'"); db.exec(`insert into auth_credentials (provider, credential_type, identity_key) values ('anthropic', 'oauth', 'email:r${i}@example.test')`); });
    await auth();
    let go = true;
    const polls = [1, 2, 3].map(async () => { while (go) await auth(); });
    await reply("/api/auth/logout", "POST", { oauthId: "anthropic" });
    go = false;
    await Promise.all(polls);
    if ((await anthropic()).relogin) wrong++;
  }
  check("no sign-out on purpose asks to sign in again", wrong === 0, wrong);

  await login();
  const long = await code("x".repeat(20_000));
  check("a code longer than any is refused", long.by === "rust" && long.data.sent === false && long.data.reason === "the code is too long", long.data);

  const helped = async (): Promise<[number, number]> => {
    rmSync(join(root, "pids"), { force: true });
    check("a sign-in with a program of its own", (await reply<Started>("/api/auth/oauth", "POST", { oauthId: "xai-oauth" })).data.url === "https://example.test/xai");
    return (await until("its programs", async () => existsSync(join(root, "pids")) && readFileSync(join(root, "pids"), "utf8"))).split(" ").map(Number) as [number, number];
  };
  const alive = (pid: number) => { try { process.kill(pid, 0); return true; } catch { return false; } };
  // Two sign-ins at one provider: the second lands, the first is left waiting, and the user goes back.
  vault((db) => { db.exec("delete from auth_credentials where provider = 'anthropic'"); db.exec("insert into auth_credentials (provider, credential_type, identity_key) values ('anthropic', 'oauth', 'email:first@example.test')"); });
  await login();
  await login();
  await code("land email:second@example.test");
  await until("the second account", async () => (settings().activeAccount as Record<string, string> | undefined)?.anthropic === "oauth:email:second@example.test");
  vault((db) => db.exec("update auth_credentials set disabled_cause = case when identity_key like '%first%' then null else 'made-up' end where provider = 'anthropic'"));
  const accounts = () => JSON.stringify(vault((db) => db.query("select identity_key, disabled_cause from auth_credentials where provider = 'anthropic' order by id").all()));
  const chosen = accounts();

  const given = await helped();
  await L.give(door, { "provider-sign-in": "typescript" });
  await until("the engine's group again", async () => (await auth()).by === "typescript");
  await until("the programs ended by the change", async () => !given.some(alive));
  const card = await until("why, on the card", async () => { const { data: d } = await auth(); return [...d.majors, ...d.others].find((p) => p.oauthId === "xai-oauth")?.oauthError; });
  check("a change of owner ends a sign-in and says so", card.message.includes("sign-in was stopped"), card);
  check("ending a sign-in that was left waiting switches no account", accounts() === chosen, accounts());
  await login();
  const longThere = await code("x".repeat(20_000));
  check("the TypeScript engine refuses such a code alike", longThere.by === "typescript" && longThere.data.sent === false && longThere.data.reason === "the code is too long", longThere);
  await L.give(door, {});
  await until("Rust once more", async () => (await auth()).by === "rust");

  // A broker that still waits ends with the front door, and so does what another one started.
  check("a broker that waits", (await login()).data.started);
  const last = await helped();
  await L.stop(door);
  await until("nothing of the sign-in left", async () => !last.some(alive));
  check("what a sign-in started ends with the front door", true);
  await until("no broker left", async () => (await Bun.$`pgrep -f ${`${root}.*auth-broker login anthropic`}`.nothrow().quiet()).exitCode !== 0);
  check("it does not outlive the front door", true);
});
