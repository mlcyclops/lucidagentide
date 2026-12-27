// Fixture generator for the report stores: runs desktop/report_store.ts and the read side of desktop/goal_memory.ts
// on file trees it builds, and records what they return. Rust replays it in tests/ts_reports_differential.rs.
//
// Run from the repo root (it needs a home of its own, because report_store.ts reads the home folder at import):
//   HOME=$(mktemp -d) bun native/crates/lucid-jobs/diff/gen_reports.ts
//
// Results are JSON.stringify of what the TypeScript returns, so lone surrogates and number formats are compared as
// the engine sends them. A tree entry is { path, kind: "file"|"dir"|"link"|"fifo", text?, target?, mtime? } with the
// path under the home folder and mtime as "<seconds>.<nine digits>", set with touch so that both sides get the same
// nanoseconds. `pad: [char, length]` pads the text with that character to that many UTF-16 units (all ASCII here).
import { homedir } from "node:os";
import { join } from "node:path";
import { lstatSync, mkdirSync, readdirSync, readFileSync, readlinkSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { archiveBrief, deleteBrief, listBriefs, readBrief, restoreBrief } from "../../../../desktop/report_store.ts";
import { listGoalReports, readGoalReport, summarizeReport } from "../../../../desktop/goal_memory.ts";

const HOME = homedir();
if (!HOME.includes("tmp")) throw new Error(`run with HOME set to a temporary folder, not ${HOME}`);

type Entry = { path: string; kind: "file" | "dir" | "link" | "fifo"; text?: string; pad?: [string, number]; target?: string; mtime?: string };
type Op =
  | { op: "listBriefs"; limit?: number; archived?: boolean }
  | { op: "readBrief"; rel: string; archived?: boolean }
  | { op: "archiveBrief" | "restoreBrief" | "deleteBrief"; rel: string }
  | { op: "listGoalReports"; ws: string; limit?: number; archived?: boolean }
  | { op: "readGoalReport"; ws: string; rel: string }
  | { op: "tree" };

function clear() {
  for (const f of readdirSync(HOME)) rmSync(join(HOME, f), { recursive: true, force: true });
}

function build(tree: Entry[]) {
  for (const e of tree) {
    const p = join(HOME, e.path);
    mkdirSync(join(p, ".."), { recursive: true });
    if (e.kind === "dir") mkdirSync(p, { recursive: true });
    else if (e.kind === "file") writeFileSync(p, e.pad ? (e.text ?? "").padEnd(e.pad[1], e.pad[0]) : e.text ?? "");
    else if (e.kind === "link") symlinkSync(e.target!, p);
    else if (Bun.spawnSync(["mkfifo", p]).exitCode !== 0) throw new Error("mkfifo");
  }
  // Times last: making a file in a folder changes the folder's.
  for (const e of tree) {
    if (!e.mtime || e.kind === "link") continue;
    if (Bun.spawnSync(["touch", "-m", "-d", `@${e.mtime}`, join(HOME, e.path)]).exitCode !== 0) throw new Error("touch");
  }
}

/** Every name under the home folder with what it is, sorted, so the state after a move can be compared. */
function tree(dir = HOME, rel = ""): string[] {
  const out: string[] = [];
  for (const f of readdirSync(dir).sort()) {
    const p = join(dir, f), r = rel ? `${rel}/${f}` : f;
    const st = lstatSync(p);
    if (st.isSymbolicLink()) out.push(`${r} -> ${readlinkSync(p)}`);
    else if (st.isDirectory()) out.push(`${r}/`, ...tree(p, r));
    else if (st.isFIFO()) out.push(`${r} |`);
    else out.push(`${r} = ${readFileSync(p, "utf8")}`);
  }
  return out;
}

function run(op: Op): string {
  const ws = (w: string) => join(HOME, w);
  switch (op.op) {
    case "listBriefs": return JSON.stringify(listBriefs(op.limit ?? 50, op.archived ?? false));
    case "readBrief": return JSON.stringify(readBrief(op.rel, op.archived ?? false));
    case "archiveBrief": return JSON.stringify(archiveBrief(op.rel));
    case "restoreBrief": return JSON.stringify(restoreBrief(op.rel));
    case "deleteBrief": return JSON.stringify(deleteBrief(op.rel));
    case "listGoalReports": return JSON.stringify(listGoalReports(ws(op.ws), op.limit ?? 50, op.archived ?? false));
    case "readGoalReport": return JSON.stringify(readGoalReport(ws(op.ws), op.rel));
    case "tree": return JSON.stringify(tree());
  }
}

const B = ".omp/lucid-briefs";
const A = `${B}/archived`;
const L = "ws/.omp/loops";
const T = (n: number) => `17${String(n).padStart(8, "0")}.${String(n * 7919 % 1000000000).padStart(9, "0")}`;
const brief = (name: string, text: string, n: number, dir = B): Entry => ({ path: `${dir}/${name}`, kind: "file", text, mtime: T(n) });
const aar = (name: string, text: string, n: number, dir = L): Entry => ({ path: `${dir}/${name}`, kind: "file", text, mtime: T(n) });
const LONG = "x".repeat(118);

const scenarios: { name: string; tree: Entry[]; ops: Op[] }[] = [
  {
    name: "briefs are listed newest first with id, role and title from the file",
    tree: [
      brief("lx1a-executive.md", "# Engineering Update\n\nbody", 3),
      brief("lx1b-security.md", "intro\n#   Security brief  \nmore", 5),
      brief("lx1c-developer.md", "no heading at all", 1),
      brief("lx1d-evals.md", "#\n\n  Title after blank lines\n", 4),
      brief("Upper9-Mixed-Role.md", "# Mixed\r\nrest", 2),
      brief("no_dash.md", "# Plain", 6),
      brief("abc-.md", "# Empty role", 7),
      brief("abc-x.MD.md", "# Odd name", 8),
      brief("notes.txt", "# Not markdown", 9),
      { path: `${B}/dir.md`, kind: "dir", mtime: T(10) },
      brief("emoji-cut.md", `# ${LONG}\u{1F600}tail`, 11),
      brief("ws-only.md", "#  ", 12),
      brief("ws-nl.md", "# \n", 13),
      brief("bom-x.md", "\uFEFF# With BOM", 14),
      brief("tab-x.md", "#\tTabbed\u2028next", 15),
      brief("cr-x.md", "x\r# After CR", 16),
    ],
    ops: [{ op: "listBriefs" }, { op: "listBriefs", limit: 3 }, { op: "listBriefs", limit: 0 }, { op: "listBriefs", archived: true }],
  },
  {
    name: "a missing store lists nothing",
    tree: [],
    ops: [{ op: "listBriefs" }, { op: "listBriefs", archived: true }, { op: "readBrief", rel: "x.md" }, { op: "archiveBrief", rel: "x.md" }, { op: "deleteBrief", rel: "x.md" }],
  },
  {
    name: "a brief is read only inside its store",
    tree: [
      brief("a1-executive.md", "# One\nbody", 1),
      brief("a2-executive.md", "# Archived one", 2, A),
      { path: ".omp/secret.md", kind: "file", text: "secret", mtime: T(3) },
      { path: "outside.md", kind: "file", text: "outside", mtime: T(4) },
    ],
    ops: [
      { op: "readBrief", rel: "a1-executive.md" },
      { op: "readBrief", rel: "a2-executive.md" },
      { op: "readBrief", rel: "a2-executive.md", archived: true },
      { op: "readBrief", rel: "archived/a2-executive.md" },
      { op: "readBrief", rel: "../secret.md" },
      { op: "readBrief", rel: "../../outside.md" },
      { op: "readBrief", rel: "/etc/hostname" },
      { op: "readBrief", rel: "" },
      { op: "readBrief", rel: "." },
      { op: "readBrief", rel: "archived" },
      { op: "readBrief", rel: "sub/../a1-executive.md" },
      { op: "readBrief", rel: "a1-executive.md\u0000" },
      { op: "readBrief", rel: "missing.md" },
    ],
  },
  {
    name: "archive, restore and delete move only inside the store",
    tree: [
      brief("b1-executive.md", "# B1", 1),
      brief("b2-security.md", "# B2", 2),
      brief("b3-evals.md", "# B3 archived", 3, A),
      brief("b2-security.md", "# B2 old archived copy", 4, A),
      { path: `${B}/sub`, kind: "dir", mtime: T(5) },
      { path: ".omp/other.md", kind: "file", text: "other", mtime: T(6) },
    ],
    ops: [
      { op: "deleteBrief", rel: "b1-executive.md" },
      { op: "archiveBrief", rel: "b1-executive.md" },
      { op: "archiveBrief", rel: "b1-executive.md" },
      { op: "listBriefs" },
      { op: "listBriefs", archived: true },
      { op: "restoreBrief", rel: "b3-evals.md" },
      { op: "archiveBrief", rel: "b2-security.md" },
      { op: "deleteBrief", rel: "b1-executive.md" },
      { op: "deleteBrief", rel: "b1-executive.md" },
      { op: "archiveBrief", rel: "../other.md" },
      { op: "archiveBrief", rel: "sub" },
      { op: "archiveBrief", rel: "" },
      { op: "archiveBrief", rel: "archived" },
      { op: "restoreBrief", rel: "../lucid-briefs/b3-evals.md" },
      { op: "deleteBrief", rel: "" },
      { op: "deleteBrief", rel: ".." },
      { op: "tree" },
    ],
  },
  {
    name: "links in the brief store are followed as the TypeScript does",
    tree: [
      { path: "elsewhere/real.md", kind: "file", text: "# Real through a link", mtime: T(1) },
      { path: `${B}/l1-link.md`, kind: "link", target: "../../elsewhere/real.md" },
      { path: `${B}/l2-broken.md`, kind: "link", target: "../../elsewhere/none.md" },
      brief("l3-plain.md", "# Plain", 2),
      { path: `${A}/l4-alink.md`, kind: "link", target: "../../../elsewhere/real.md" },
    ],
    ops: [
      { op: "readBrief", rel: "l1-link.md" },
      { op: "archiveBrief", rel: "l1-link.md" },
      { op: "listBriefs", archived: true },
      { op: "deleteBrief", rel: "l4-alink.md" },
      { op: "tree" },
    ],
  },
  {
    name: "after-action reports are listed newest first with goal and outcome",
    tree: [
      aar("aaa-first.report.md", "# After-Action Report: First goal\n\n**✅ Goal met** - done\n", 2),
      aar("bbb-second.report.md", "# After-Action Report: Second goal\n\n**🛑 Cancelled** - stopped by you\n", 4),
      aar("ccc-third.report.md", "# After-Action Report: Third\n\n**⏹️ Stopped** - cap\n", 3),
      aar("ddd-fourth.report.md", "no title\n**❗ Failed**", 1),
      aar("eee.report.md", "# After-Action Report:\n\nnext line", 5),
      aar("fff-x.report.md", `# After-Action Report: ${LONG}\u{1F680} long`, 6),
      aar("ggg-x.report.md", "# After-Action Report:   \n", 7),
      aar("hhh-x.report.md", "#After-Action Report: no space", 8),
      aar("iii-x.report.md", "**✅ Goal met**\n# After-Action Report: Late title  ", 9),
      aar("jjj-x.report.md", "# After-Action Report: X\n***✅ Triple** and **❗ second**", 10),
      aar("kkk-x.report.md", "# After-Action Report: Y\n**✅ open\nline** end", 11),
      aar("lll-x.report.md", "# After-Action Report: Z\n**✅**", 12),
      aar("mmm-x.md", "# memory file, not a report", 13),
      aar("nnn-x.report.md", "# After-Action Report: Archived\n**✅ Goal met**", 14, `${L}/archived`),
      aar("ooo-x.report.md", "# After-Action Report: deep\n", 15, `${L}/archived/deeper`),
      { path: `${L}/ppp-dir.report.md`, kind: "dir", mtime: T(16) },
      aar("q-r-s.report.md", "# After-Action Report: dashes", 17),
      aar("plain.preflight.md", "# preflight", 18),
    ],
    ops: [
      { op: "listGoalReports", ws: "ws" },
      { op: "listGoalReports", ws: "ws", limit: 2 },
      { op: "listGoalReports", ws: "ws", archived: true },
      { op: "listGoalReports", ws: "none" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/aaa-first.report.md" },
      { op: "readGoalReport", ws: "ws", rel: ".omp\\loops\\bbb-second.report.md" },
      { op: "readGoalReport", ws: "ws", rel: ".omp//loops///ccc-third.report.md" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/archived/nnn-x.report.md" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/nnn-x.report.md" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/archived/deeper/ooo-x.report.md" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/mmm-x.md" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/plain.preflight.md" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/ppp-dir.report.md" },
      { op: "readGoalReport", ws: "ws", rel: "../../../etc/passwd" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/.." },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/" },
      { op: "readGoalReport", ws: "ws", rel: "/.omp/loops/aaa-first.report.md" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/archived" },
      { op: "readGoalReport", ws: "ws", rel: "" },
    ],
  },
  {
    name: "links at .omp, loops, archived or the report are refused",
    tree: [
      aar("aaa-x.report.md", "# After-Action Report: real\n", 1, "out"),
      { path: "ws/.omp/loops/aaa-x.report.md", kind: "link", target: "../../../out/aaa-x.report.md" },
      aar("bbb-x.report.md", "# After-Action Report: kept\n", 2),
      { path: "ws2/.omp", kind: "link", target: "../out2" },
      aar("ccc-x.report.md", "# After-Action Report: behind linked .omp\n", 3, "out2/loops"),
      { path: "ws3/.omp/loops", kind: "link", target: "../../out3" },
      aar("ddd-x.report.md", "# After-Action Report: behind linked loops\n", 4, "out3"),
      { path: "ws4/.omp/loops/archived", kind: "link", target: "../../../out4" },
      aar("eee-x.report.md", "# After-Action Report: behind linked archive\n", 5, "out4"),
      { path: "alias", kind: "link", target: "ws" },
    ],
    ops: [
      { op: "listGoalReports", ws: "ws" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/aaa-x.report.md" },
      { op: "listGoalReports", ws: "ws2" },
      { op: "readGoalReport", ws: "ws2", rel: ".omp/loops/ccc-x.report.md" },
      { op: "listGoalReports", ws: "ws3" },
      { op: "listGoalReports", ws: "ws4", archived: true },
      { op: "readGoalReport", ws: "ws4", rel: ".omp/loops/archived/eee-x.report.md" },
      { op: "listGoalReports", ws: "alias" },
      { op: "readGoalReport", ws: "alias", rel: ".omp/loops/bbb-x.report.md" },
    ],
  },
  {
    name: "a linked .omp is allowed when the workspace is the home folder",
    tree: [
      { path: ".omp", kind: "link", target: "realomp" },
      aar("aaa-x.report.md", "# After-Action Report: home\n**✅ Goal met**", 1, "realomp/loops"),
    ],
    ops: [
      { op: "listGoalReports", ws: "" },
      { op: "readGoalReport", ws: "", rel: ".omp/loops/aaa-x.report.md" },
      { op: "listBriefs" },
    ],
  },
  {
    name: "a FIFO and a file over 8 MiB are skipped",
    tree: [
      { path: `${L}/aaa-fifo.report.md`, kind: "fifo" },
      { ...aar("bbb-big.report.md", "# After-Action Report: Big\n", 1), pad: ["x", 8 * 1024 * 1024 + 1] },
      { ...aar("ccc-cap.report.md", "# After-Action Report: At cap\n", 2), pad: ["y", 8 * 1024 * 1024] },
    ],
    ops: [
      { op: "listGoalReports", ws: "ws" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/aaa-fifo.report.md" },
      { op: "readGoalReport", ws: "ws", rel: ".omp/loops/bbb-big.report.md" },
    ],
  },
];

const summaries = [
  "# After-Action Report: Fix the auth flow\n\n**✅ Goal met** - all tests pass\n\n## Scoreboard\n",
  "# After-Action Report: Big job\n\n**⏹️ Stopped** - hit the iteration cap\n",
  "not a report",
  "",
  "# After-Action Report:\tTabbed\r\n**🛑 Cancelled**",
  "#\n\nAfter-Action Report: across lines\n",
  "# After-Action Report: \u2028next",
  "  # After-Action Report: indented",
  "x\n# After-Action Report: second line\n# After-Action Report: third line",
  `# After-Action Report: ${"y".repeat(119)}\u{1F600}`,
  `# After-Action Report: ${"y".repeat(119)}\u{1F600}z`,
  "# After-Action Report: trailing spaces   \n",
  "# After-Action Report: \u00a0nbsp\u00a0",
  "**⏹ no variation selector**",
  "**❗ a** **✅ b**",
  "****✅ four stars**",
  "**✅ ends at end",
  "**✅ one * star**",
  "**✅  spaced  **",
  "# After-Action Report: a\r# After-Action Report: b",
  "\uFEFF# After-Action Report: bom",
];

clear();
const out = {
  summaries: summaries.map((md) => ({ md, expected: JSON.stringify(summarizeReport(md)) })),
  scenarios: scenarios.map((s) => {
    clear();
    build(s.tree);
    const results = s.ops.map((op) => ({ op, expected: run(op) }));
    return { name: s.name, tree: s.tree, results };
  }),
};
clear();
const file = join(import.meta.dir, "../../../fixtures/lucid-jobs/reports.json");
mkdirSync(join(file, ".."), { recursive: true });
writeFileSync(file, JSON.stringify(out, null, 1) + "\n");
console.log(`wrote ${file}`);
