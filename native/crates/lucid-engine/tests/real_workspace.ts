// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "workspace" with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): every route of the group through the public port, that the engine follows a switch of the folder
// (its agent starts again in it), the routes lent to it, the settings in its hands, and the way to the TypeScript group
// and back. Home, data root and workspace are temporary folders, the agent is the house fake one, clones come from a
// folder of this run and every token is made up. Run by hand like real_engine.ts, with git and openssl:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_workspace.ts BINARY'

import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { check, lucid, until, type Door } from "./real_common.ts";

const FIXED = mkdtempSync(join(tmpdir(), "lucid-real-git-"));
const sh = (...args: string[]): void => {
  const p = Bun.spawnSync(args, { cwd: FIXED, env: { ...process.env, GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: "/dev/null" } });
  if (p.exitCode !== 0) throw new Error(p.stderr.toString());
};
sh("openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=127.0.0.1", "-keyout", "key.pem", "-out", "cert.pem");
sh("git", "-c", "init.defaultBranch=main", "init", "-q", "source");
writeFileSync(join(FIXED, "source", "a.txt"), "a\n");
sh("git", "-C", "source", "add", ".");
sh("git", "-C", "source", "-c", "user.name=T", "-c", "user.email=t@example.invalid", "commit", "-qm", "one");
sh("git", "clone", "-q", "--bare", "source", "origin/repo.git");

/** A git host that sends every address under /moved/ elsewhere. */
const asked: string[] = [];
const remote = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  tls: { cert: Bun.file(join(FIXED, "cert.pem")), key: Bun.file(join(FIXED, "key.pem")) },
  fetch(req) {
    const u = new URL(req.url);
    asked.push(u.pathname);
    if (u.pathname.startsWith("/moved/")) return new Response(null, { status: 302, headers: { location: `https://127.0.0.1:${remote.port}/gone` } });
    return new Response("no", { status: 404 });
  },
});
Object.assign(process.env, {
  GIT_CONFIG_NOSYSTEM: "1", GIT_SSL_NO_VERIFY: "true", NODE_TLS_REJECT_UNAUTHORIZED: "0",
  GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: `url.${join(FIXED, "origin")}/.insteadOf`, GIT_CONFIG_VALUE_0: "https://git.invalid/",
});

const L = await lucid((root) => {
  const steps = join(root, "steps.json");
  writeFileSync(steps, JSON.stringify({ chat: true, prompts: { hello: [{ chunk: "hi" }] } }));
  return `Object.assign(process.env, ${JSON.stringify({ FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: steps, FAKE_ACP_TRACE: join(root, "trace") })});`;
});
const { root, data, home, ws, ask, reply } = L;

const other = join(home, "other");
mkdirSync(other, { recursive: true });
sh("git", "clone", "-q", "source", other);
const clones = join(home, ".omp", "lucid-workspaces");

interface Info { current: string; recent: { path: string }[]; cloned?: boolean; error?: string }
interface Mode { id: string; mode: string }
interface Row { path: string; source: string }
interface Traced { side: boolean; start?: { args: string[] } }
/** How often the chat's agent was started. */
const starts = (): number => readFileSync(join(root, "trace"), "utf8").split("\n").filter(Boolean).filter((line) => {
  const traced: Traced = JSON.parse(line); // a line the fake agent wrote
  return traced.start && !traced.side;
}).length;
const turn = async (): Promise<void> => {
  const answer = await (await ask("POST", "/api/chat", { text: "hello" })).text();
  check("a turn", answer.includes('"done"'), answer);
};
/** The folder the engine says Main works in. */
const engineFolder = async (): Promise<string> => JSON.stringify((await reply<unknown>("/api/repo/context")).data);
const restartsAfter = async (what: string, change: () => Promise<unknown>): Promise<void> => {
  await turn();
  const before = starts();
  await change();
  await turn();
  check(`${what}: the agent starts again`, starts() > before, [before, starts()]);
};
const clone = async (body: unknown): Promise<{ by: string; ok: boolean; data: Info }> => {
  const r = await ask("POST", "/api/workspace/clone", body);
  const parsed = await r.json() as { ok: boolean; data: Info }; // the engine's own answer; each check reads it
  return { by: r.headers.has("date") ? "typescript" : "rust", ...parsed };
};

await L.run(async () => {
  const door: Door = await L.start();

  console.log("\nevery route of the group, through the public port");
  const info = await reply<Info>("/api/workspace");
  check("GET /api/workspace: the front door's own", info.by === "rust" && info.data.current === ws, info);
  await restartsAfter("POST /api/workspace", async () => {
    const set = await reply<Info>("/api/workspace", "POST", { path: other });
    check("POST /api/workspace: the front door's own", set.by === "rust" && set.data.current === other, set);
  });
  check("and the engine works in the new folder", (await engineFolder()).includes(other), await engineFolder());

  await reply("/api/workspace", "POST", { path: ws });
  const removed = await reply<Info>("/api/workspace/recent-remove", "POST", { path: other });
  check("POST /api/workspace/recent-remove", removed.by === "rust" && !removed.data.recent.some((r) => r.path === other), removed);

  const profile = await reply<{ empty: boolean; asked: boolean }>("/api/workspace/setup-profile");
  check("/api/workspace/setup-profile", profile.by === "rust" && !profile.data.asked, profile);
  const made = await reply<{ ok: boolean; created: string[] }>("/api/workspace/agents-init", "POST", { purpose: "app", scan: false });
  check("POST /api/workspace/agents-init", made.by === "rust" && made.data.ok && existsSync(join(ws, "AGENTS.md")), made);
  const dismissed = await reply<{ asked: boolean }>("/api/workspace/setup-dismiss", "POST", {});
  check("POST /api/workspace/setup-dismiss", dismissed.by === "rust" && dismissed.data.asked, dismissed);

  await turn();
  const session = (await reply<{ sessionId: string }>("/api/session/busy")).data.sessionId;
  const mode = await reply<Mode>("/api/session-mode", "POST", { mode: "search" });
  check("POST /api/session-mode: for the session the engine is on", mode.by === "rust" && mode.data.id === session && mode.data.mode === "search", [session, mode]);
  const read = await reply<Mode>("/api/session-mode");
  check("GET /api/session-mode", read.by === "rust" && read.data.mode === "search", read);

  const choices = await reply<Row[]>("/api/repo/choices");
  check("/api/repo/choices: the workspace first", choices.by === "rust" && choices.data[0]?.path === ws && choices.data[0].source === "workspace", choices);

  const github = await ask("GET", "/api/repo/github");
  check("GET /api/repo/github: lent to the engine, which answers", github.status === 200 && github.headers.has("date"), github.status);

  await restartsAfter("POST /api/workspace/clone", async () => {
    const got = await clone({ url: "https://git.invalid/repo.git" });
    check("POST /api/workspace/clone: the front door's own", got.by === "rust" && got.ok && got.data.cloned && got.data.current === join(clones, "repo"), got);
  });
  check("and the engine works in the clone", (await engineFolder()).includes(join(clones, "repo")), await engineFolder());
  const refused = await clone({ url: "https://host.invalid/x.git", pat: "made-up-token", patHost: "other.invalid" });
  check("a token for another host is refused", refused.by === "rust" && !refused.ok && !JSON.stringify(refused).includes("made-up-token"), refused);
  const host = `127.0.0.1:${remote.port}`;
  const movedTo = await clone({ url: `https://${host}/moved/thing`, pat: "made-up-token", patHost: host });
  check("a redirected clone is answered by the engine", movedTo.by === "typescript" && !movedTo.ok && !existsSync(join(clones, "thing")), movedTo);
  check("which asked where the repository went", asked.some((p) => p.startsWith("/moved/")), asked);

  console.log("\nthe settings in the engine's hands");
  await L.give(door, { settings: "typescript" });
  await until("the engine to have the settings", async () => {
    // Not a lent route: the engine answers it only once the group is its own.
    const r = await ask("GET", "/api/ui/prefs");
    return r.ok && r.headers.has("date");
  });
  await restartsAfter("POST /api/workspace with the engine's settings", async () => {
    const set = await reply<Info>("/api/workspace", "POST", { path: other });
    const written: { workspace: string } = JSON.parse(readFileSync(join(data, "gui.json"), "utf8")); // the engine wrote it
    check("the front door answers, the engine writes", set.by === "rust" && set.data.current === other && written.workspace === other, set);
  });

  console.log("\nthe group in the engine's hands");
  await L.give(door, { workspace: "typescript" });
  await until("the engine to answer", async () => (await reply("/api/workspace")).by === "typescript");
  const theirs = await reply<Info>("/api/workspace");
  check("and it reads what the front door wrote", theirs.data.current === other, theirs);
  await reply("/api/workspace", "POST", { path: ws });
  await L.give(door, {});
  await until("the front door to answer again", async () => (await reply("/api/workspace")).by === "rust");
  const back = await reply<Info>("/api/workspace");
  check("back, it reads what the engine wrote", back.data.current === ws, back);
  await L.stop(door);
}).finally(() => {
  void remote.stop(true);
  rmSync(FIXED, { recursive: true, force: true });
});
