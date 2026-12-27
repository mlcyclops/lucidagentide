// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old/new visual comparison (docs/parity/visual/README.md).
//   bun tools/visual_compare/cli.ts run [--screen S01,S09] [--theme lucid-dark,lucid-light] [--size 1440x900,940x600]
//        [--out DIR] [--publish] [--report-only] [--port N] [--jobs N] [--reuse-old]
//   bun tools/visual_compare/cli.ts compare OLD.json NEW.json [--report-only]
//   bun tools/visual_compare/cli.ts selftest
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { compare, type Difference } from "./compare.ts";
import { selftest } from "./selftest.ts";
import { setup } from "./setup.ts";
import { sheets } from "./sheet.ts";
import type { Dump, Screen, Shot } from "./types.ts";

const REPO = resolve(import.meta.dir, "..", "..");
const VISUAL = join(REPO, "docs", "parity", "visual");

function screensFrom(only: string | undefined): Screen[] {
  const dir = join(VISUAL, "screens");
  const all = readdirSync(dir).filter((f) => f.endsWith(".json")).sort().map((f) => JSON.parse(readFileSync(join(dir, f), "utf8")) as Screen);
  if (!only) return all;
  return only.split(",").map((id) => {
    const s = all.find((x) => x.id === id);
    if (!s) throw new Error(`no screen ${id} in ${dir}`);
    return s;
  });
}

const read = (file: string): Dump | null => (existsSync(file) ? (JSON.parse(readFileSync(file, "utf8")) as Dump) : null);
const cell = (s: string) => s.replaceAll("|", "\\|");

function report(screen: Screen, rows: { key: string; diffs: Difference[]; problems: string[]; fonts: string }[]): string {
  const out = [`# ${screen.id} ${screen.title}`, ""];
  if (screen.blocked) out.push(`Old side not captured: ${screen.blocked}`, "");
  for (const r of rows) {
    out.push(`## ${r.key}`, "", `Fonts drawn: ${r.fonts}`, "");
    for (const p of r.problems) out.push(`- ${p}`);
    if (r.problems.length) out.push("");
    out.push(`${r.diffs.length} differences`, "");
    if (r.diffs.length) out.push("| element | what | old | new |", "|---|---|---|---|", ...r.diffs.map((d) => `| ${d.element} | ${d.what} | ${cell(d.old)} | ${cell(d.new)} |`), "");
  }
  return out.join("\n");
}

const fontsOf = (d: Dump | null) => [...new Set(Object.values(d?.elements ?? {}).map((m) => m?.text?.used ?? m?.text?.family).filter(Boolean))].join(", ") || "none measured";

async function run(argv: string[]): Promise<number> {
  const { values: f } = parseArgs({
    args: argv,
    options: {
      screen: { type: "string" }, theme: { type: "string", default: "lucid-dark,lucid-light" }, size: { type: "string", default: "1440x900,940x600" },
      out: { type: "string" }, publish: { type: "boolean" }, "report-only": { type: "boolean" }, port: { type: "string", default: "7861" },
      jobs: { type: "string", default: "2" }, "reuse-old": { type: "boolean" },
    },
  });
  const screens = screensFrom(f.screen);
  const shots: Shot[] = f.theme!.split(",").flatMap((theme) => f.size!.split(",").map((size) => {
    const [width, height] = size.split("x").map(Number);
    if ((theme !== "lucid-dark" && theme !== "lucid-light") || !width || !height) throw new Error(`bad --theme ${theme} or --size ${size}`);
    return { theme, width, height };
  }));
  const out = resolve(f.out ?? join(tmpdir(), `lucid-visual-compare-${process.getuid?.() ?? 0}`));
  const oldDir = join(out, "old"), newDir = join(out, "new"), sheetDir = f.publish ? join(VISUAL, "sheets") : join(out, "sheets");
  for (const d of [oldDir, newDir, sheetDir]) mkdirSync(d, { recursive: true });
  const chromium = await setup(REPO);
  const stem = (s: Screen, shot: Shot) => `${s.id}-${shot.theme}-${shot.width}x${shot.height}`;
  const oldFailed = new Map<string, string>();

  const captured = screens.filter((s) => s.old);
  if (!f["reuse-old"] && captured.length) {
    // The harness reads the browser path when its module loads, so it is set before old.ts (which loads it) runs.
    process.env.LUCID_PARITY_CHROMIUM = chromium;
    const { captureOld } = await import("./old.ts");
    const queue = shots.map((shot, i) => ({ shot, port: Number(f.port) + i }));
    const worker = async () => {
      for (let job = queue.shift(); job; job = queue.shift()) {
        console.error(`old side: ${job.shot.theme} ${job.shot.width}x${job.shot.height}`);
        for (const s of captured) for (const ext of ["json", "png", "net.json"]) rmSync(join(oldDir, `${stem(s, job.shot)}.${ext}`), { force: true });
        for (const [id, why] of await captureOld(REPO, captured, job.shot, job.port, join(out, "work"), oldDir)) oldFailed.set(`${id} ${job.shot.theme} ${job.shot.width}x${job.shot.height}`, why);
      }
    };
    await Promise.all(Array.from({ length: Math.max(1, Number(f.jobs)) }, worker));
    for (const [k, why] of oldFailed) console.error(`old side failed: ${k}: ${why}`);
  }

  console.error("new side: cargo test -p lucid-ui --test visual_compare");
  for (const s of screens) for (const shot of shots) for (const ext of ["json", "png"]) rmSync(join(newDir, `${stem(s, shot)}.${ext}`), { force: true });
  execFileSync("cargo", ["test", "--locked", "-p", "lucid-ui", "--test", "visual_compare", "--", "--ignored", "--exact", "capture", "--nocapture"], {
    cwd: join(REPO, "native"),
    stdio: ["ignore", "inherit", "inherit"],
    env: {
      ...process.env,
      LUCID_VISUAL_OUT: newDir,
      LUCID_VISUAL_OLD: oldDir,
      LUCID_VISUAL_SCREENS: screens.map((s) => s.id).join(","),
      LUCID_VISUAL_SHOTS: shots.map((s) => `${s.theme}:${s.width}x${s.height}`).join(","),
    },
  });

  const jobs: Parameters<typeof sheets>[2] = [];
  let total = 0, broken = 0;
  for (const s of screens) {
    const rows = [];
    for (const shot of shots) {
      const name = stem(s, shot);
      const a = read(join(oldDir, `${name}.json`)), b = read(join(newDir, `${name}.json`));
      const problems = [...(a?.problems ?? []).map((p) => `old: ${p}`), ...(b?.problems ?? []).map((p) => `new: ${p}`)];
      if (s.old && !a) problems.push("old: nothing captured");
      if (!b) problems.push("new: nothing captured");
      broken += problems.length;
      const diffs = a && b ? compare(a, b) : [];
      total += diffs.length;
      rows.push({ key: `${shot.theme} ${shot.width}x${shot.height}`, diffs, problems, fonts: `old: ${s.old ? fontsOf(a) : "not captured"}; new: ${fontsOf(b)}` });
      jobs.push({
        file: join(sheetDir, `${name}.webp`),
        shot,
        panels: [
          { label: `${s.id} old (Electron) ${shot.theme} ${shot.width}x${shot.height}`, png: join(oldDir, `${name}.png`), missing: s.blocked ?? "not captured" },
          { label: `${s.id} new (Rust) ${shot.theme} ${shot.width}x${shot.height}`, png: join(newDir, `${name}.png`), missing: "not captured" },
        ],
      });
      console.log(`${name}: ${diffs.length} differences, ${problems.length} problems`);
    }
    writeFileSync(join(sheetDir, `${s.id}.md`), report(s, rows));
  }
  await sheets(REPO, chromium, jobs);
  console.log(`${total} differences, ${broken} problems; sheets and tables in ${sheetDir}`);
  return !f["report-only"] && total + broken ? 1 : 0;
}

const [cmd, ...rest] = process.argv.slice(2);
try {
  if (cmd === "run") process.exit(await run(rest));
  else if (cmd === "compare" && rest.length >= 2) {
    const diffs = compare(read(rest[0])!, read(rest[1])!);
    for (const d of diffs) console.log(`${d.element}: ${d.what}: ${d.old} -> ${d.new}`);
    console.log(`${diffs.length} differences`);
    process.exit(diffs.length && !rest.includes("--report-only") ? 1 : 0);
  } else if (cmd === "selftest") process.exit(await selftest(REPO, await setup(REPO), mkdtempSync(join(tmpdir(), "lucid-visual-selftest-"))));
  else {
    console.error("usage: cli.ts run|compare|selftest (see the header of this file)");
    process.exit(2);
  }
} catch (e) {
  console.error(`visual_compare ${cmd}: ${e instanceof Error ? e.message : String(e)}`);
  process.exit(2);
}
