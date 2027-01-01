// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "reports" with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): every route of the group through the public port, one writer of its files, the start's cleaning of
// the report copies, the callers of the group's modules inside the TypeScript engine, and the way to the TypeScript
// engine and back. Home, data root and workspace are temporary folders, git is real, `gh` and the speech server are
// stand-ins. Run by hand like real_engine.ts, which also keeps every fetch from leaving the machine:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_reports.ts BINARY'

import { existsSync, mkdirSync, readdirSync, readFileSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until, type Door } from "./real_common.ts";

/** A speech server that answers every text with the same short WAV: 16 bit mono at 8 kHz, two samples. */
const wav = Buffer.concat([Buffer.from("RIFF"), Buffer.from([40, 0, 0, 0]), Buffer.from("WAVEfmt "), Buffer.from([16, 0, 0, 0, 1, 0, 1, 0, 0x40, 0x1f, 0, 0, 0x80, 0x3e, 0, 0, 2, 0, 16, 0]), Buffer.from("data"), Buffer.from([4, 0, 0, 0, 1, 0, 2, 0])]);
let spoken = 0;
const speech = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: () => { spoken++; return new Response(wav, { headers: { "content-type": "audio/wav" } }); } });
process.env.OPENAI_TTS_URL = `http://127.0.0.1:${speech.port}`;
process.env.OPENAI_API_KEY = "a-stand-in-key";

const L = await lucid(() => "");
const { root, data, home, ws, ask, reply } = L;
/** What `gh` was asked. It is signed in. */
const asked = join(root, "gh-asked");
writeFileSync(join(root, "bin", "gh"), `#!/bin/sh\necho "$*" >> '${asked}'\ncase "$*" in\n  "auth status") exit 0 ;;\n  "auth token") echo a-stand-in-token ;;\n  *) exit 1 ;;\nesac\n`, { mode: 0o755 });

/** A repository with its two logs and one commit. */
const repository = (dir: string, origin?: string): void => {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "PROGRESS.md"), "## P-LIVE.1 Live\n**Shipped:** the token gate answers.\n- **Next:** harden it.\n");
  writeFileSync(join(dir, "DECISIONS.md"), "## ADR-0001 - A choice\n\n**Status:** Proposed\n\nWe choose the egress allowlist.\n");
  const git = (...args: string[]) => check(`git ${args[0]}`, Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", ...args], { cwd: dir }).success);
  git("init", "-q", "-b", "main");
  git("add", "-A");
  git("commit", "-qm", "feat: P-LIVE.2 the audit");
  if (origin) git("remote", "add", "origin", origin);
};
const picked = join(root, "picked");
repository(ws);
// A port nothing listens on: the fetch fails, and is on record.
repository(picked, "https://127.0.0.1:1/nobody/there.git");

const loops = join(ws, ".omp", "loops");
mkdirSync(loops, { recursive: true });
const AAR = ".omp/loops/aaa.report.md";
writeFileSync(join(ws, AAR), "# After-Action Report: First goal\n\n**Goal met**\n");

// Copies a cut-short fetch and an engine without a data folder left behind, two minutes old.
const plain = "[core]\n\trepositoryformatversion = 0\n\tbare = true\n\tlogallrefupdates = false\n";
const [kept, old] = [join(data, "report-copies", `${"a".repeat(64)}.git`), join(home, ".omp", "report-copies", `${"b".repeat(64)}.git`)];
for (const copy of [kept, old]) {
  mkdirSync(copy, { recursive: true });
  writeFileSync(join(copy, "config"), `${plain}[http]\n\textraheader = left behind\n`);
  utimesSync(join(copy, "config"), new Date(Date.now() - 120_000), new Date(Date.now() - 120_000));
}

const briefs = join(home, ".omp", "lucid-briefs");
const ledger = join(home, ".omp", "lucid-eval-metrics.jsonl");
// A Monday at 10:00 Eastern time: the rollup counts business hours only.
writeFileSync(join(home, ".omp", "lucid-latency.jsonl"), '{"id":"1","model":"seeded","ts":1767020400000,"ttftMs":500,"totalMs":900,"ok":true}\n');

interface Item { kind: string; rel: string; role: string }
interface Made { brief: string; savedRel: string }
interface Saved { rel: string; title: string }
interface Picker { repos: { path: string }[]; ghAuth: boolean; error?: string }

const items = (archived = false) => reply<Item[]>(`/api/reports${archived ? "?archived=1" : ""}`);

await L.run(async () => {
  let door: Door = await L.start();

  console.log("the report copies at the start");
  await until("the clean-ups", async () => readFileSync(join(kept, "config"), "utf8") === plain && !existsSync(join(home, ".omp", "report-copies")));
  check("the copy's config is its plain format and the old copies are gone", true);

  console.log("\nevery route of the group, through the public port");
  const made = await reply<Made>("/api/brief", "POST", { role: "developer", save: true, repos: [{ path: picked }] });
  check("/api/brief: the front door's own, saved", made.by === "rust" && made.data.brief.includes("the token gate answers") && existsSync(join(briefs, made.data.savedRel)), made);
  const brief = made.data.savedRel;
  const audit = join(home, ".omp", "lucid-audit.jsonl");
  await until("the record of the fetch", async () => readFileSync(audit, "utf8").includes("report: git fetch"));
  check("the fetch is on the engine's record", true);
  const listed = await items();
  check("/api/reports: the front door's own, the brief and the loop report", listed.by === "rust" && listed.data.some((i) => i.rel === brief && i.kind === "brief") && listed.data.some((i) => i.rel === AAR && i.kind === "aar"), listed);
  for (const [kind, rel] of [["brief", brief], ["aar", AAR]]) {
    const one = await reply<{ markdown: string }>(`/api/report?kind=${kind}&rel=${encodeURIComponent(rel!)}`);
    check(`/api/report (${kind}): the front door's own`, one.by === "rust" && one.data.markdown.startsWith("#"), one);
  }
  const ckl = await reply<{ ckl: string; rows: number }>("/api/brief/ckl");
  check("/api/brief/ckl: the front door's own", ckl.by === "rust" && ckl.data.ckl.includes("<CHECKLIST>") && ckl.data.rows > 0, ckl.by);
  const poam = await reply<{ csv: string; rows: number }>("/api/brief/poam");
  check("/api/brief/poam: the front door's own", poam.by === "rust" && poam.data.csv.includes(",") && poam.data.rows > 0, poam.by);
  const audio = await reply<{ audioB64: string; turns: number }>("/api/brief/audio", "POST", { provider: "openai-tts" });
  check("/api/brief/audio: the front door's own, each turn spoken by the engine", audio.by === "rust" && audio.data.audioB64.length > 0 && spoken === audio.data.turns && spoken > 0, [audio.by, audio.data.turns, spoken]);
  const evaluation = await reply<Saved>("/api/eval/report", "POST", { model: "live-model", runId: "r1", totalTokens: 12, tools: [] });
  check("/api/eval/report: the front door's own, the brief and the ledger line written", evaluation.by === "rust" && existsSync(join(briefs, evaluation.data.rel)) && readFileSync(ledger, "utf8").split("\n").filter(Boolean).length === 1, evaluation);
  const rollup = await reply<Saved>("/api/eval/rollup", "POST", {});
  const rolled = rollup.data.rel ? readFileSync(join(briefs, rollup.data.rel), "utf8") : "";
  check("/api/eval/rollup: the front door's own, over both ledgers", rollup.by === "rust" && rolled.includes("live-model") && rolled.includes("seeded"), rollup);

  // The moves: a brief is this program's, a loop report's files are of `center` and the route is lent.
  const moves = [
    { kind: "brief", rel: brief, by: "rust", active: join(briefs, brief), shelf: join(briefs, "archived", brief), shelved: brief },
    { kind: "aar", rel: AAR, by: "typescript", active: join(ws, AAR), shelf: join(loops, "archived", "aaa.report.md"), shelved: ".omp/loops/archived/aaa.report.md" },
  ];
  for (const { kind, rel, by, active, shelf, shelved } of moves) {
    for (const [verb, done, there] of [["archive", "archived", true], ["restore", "restored", false], ["archive", "archived", true]] as const) {
      const moved = await reply<Record<string, boolean>>(`/api/report/${verb}`, "POST", { kind, rel: verb === "restore" ? shelved : rel });
      check(`/api/report/${verb} (${kind}): answered by ${by}`, moved.by === by && moved.data[done] && existsSync(shelf) === there && existsSync(active) !== there, moved);
    }
    const gone = await reply<{ deleted: boolean }>("/api/report/delete", "POST", { kind, rel: shelved });
    check(`/api/report/delete (${kind}): answered by ${by}`, gone.by === by && gone.data.deleted && !existsSync(shelf) && !existsSync(active), gone);
  }

  const picker = await reply<Picker>("/api/report/repos");
  check("/api/report/repos: the front door's own, gh signed in", picker.by === "rust" && picker.data.ghAuth && picker.data.repos.some((r) => r.path === ws) && existsSync(join(data, "report-copies", "empty.git", "HEAD")), picker);
  const added = await reply<Picker>("/api/report/repos/add", "POST", { path: picked });
  check("/api/report/repos/add: the front door's own, the setting stored by the engine", added.by === "rust" && !added.data.error && JSON.parse(readFileSync(join(data, "gui.json"), "utf8")).reportRepos?.includes(picked), added);
  const compliance = await reply<unknown>("/api/compliance/report");
  check("/api/compliance/report: lent", compliance.by === "typescript", compliance.by);

  console.log("\none writer");
  for (const path of ["/api/reports", "/api/report/repos", "/api/compliance/report"]) {
    const direct = await L.direct(path);
    check(`the engine itself refuses ${path}`, direct.status === 409 && (await direct.text()).includes('"not_owner"'), direct.status);
  }
  const locks = [ws, picked].flatMap((d) => readdirSync(d, { recursive: true, encoding: "utf8" })).filter((f) => f.endsWith(".lock"));
  check("no lock lies in a repository or the workspace", locks.length === 0, locks);
  check("the group's lock is in the data folder", existsSync(join(data, "locks", "reports.lock")));

  console.log("\nthe callers of the group's modules inside the TypeScript engine");
  const saved = await reply<Saved>("/api/eval/rollup", "POST", {});
  await reply<unknown>("/api/personal/enable", "POST", { enabled: true });
  await reply<unknown>("/api/personal/setup", "POST", { passphrase: "a passphrase of this run" });
  const toKg = await reply<unknown>("/api/report/to-kg", "POST", { kind: "brief", rel: saved.data.rel });
  check("/api/report/to-kg reads a brief the front door wrote", toKg.by === "rust" && (toKg.data as { ok?: boolean }).ok === true, toKg);
  // The engine has not asked `gh` itself yet; it keeps the answer for a minute.
  writeFileSync(asked, "");
  const choices = await reply<unknown>("/api/repo/github?refresh=1");
  check("/api/repo/github asks gh", choices.by === "typescript" && readFileSync(asked, "utf8").includes("auth status"), [choices, readFileSync(asked, "utf8")]);
  const spawned = await reply<{ ok: boolean; reason: string }>("/api/fleet/spawn", "POST", { repoUrl: "https://github.com/acme/widgets.git" });
  check("/api/fleet/spawn takes gh's sign-in to its clone, which has no network", spawned.by === "typescript" && !spawned.data.ok && readFileSync(asked, "utf8").includes("auth token"), [spawned, readFileSync(asked, "utf8")]);
  writeFileSync(join(ws, AAR), "# After-Action Report: Second goal\n\n**Goal met**\n");
  const goals = await reply<{ rel: string }[]>("/api/goal/reports");
  check("/api/goal/reports lists the loop reports", goals.by === "rust" && goals.data.some((g) => g.rel === AAR), goals);

  console.log("\nthe way to the TypeScript engine");
  await L.give(door, { reports: "typescript" });
  const back = await until("the engine to answer", async () => { const r = await items(); return r.by === "typescript" ? r : null; });
  check("it reads what the front door wrote", back.data.some((i) => i.rel === evaluation.data.rel) && back.data.some((i) => i.rel === rollup.data.rel), back);
  const theirs = await reply<{ archived: boolean }>("/api/report/archive", "POST", { kind: "brief", rel: evaluation.data.rel });
  check("and moves it", theirs.by === "typescript" && theirs.data.archived, theirs);

  console.log("\nand back");
  await L.stop(door);
  door = await L.start();
  const [archived, active] = [await items(true), await items()];
  check("the front door reads what the engine wrote", archived.by === "rust" && archived.data.some((i) => i.rel === evaluation.data.rel) && !active.data.some((i) => i.rel === evaluation.data.rel), archived);
  await L.stop(door);
  await speech.stop(true);
});
