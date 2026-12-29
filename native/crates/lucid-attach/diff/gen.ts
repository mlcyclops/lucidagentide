// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential fixture generator for native/crates/lucid-attach. Run from the repo root:
//   bun native/crates/lucid-attach/diff/gen.ts
// Runs the TS originals over scripted inputs and writes tests/fixtures/*.json. Output is byte-stable
// (no clocks, no random ids; the store uses scripted ids and time).

import { ATTACH_EXT, ATTACH_LIMITS, ATTACH_REFUSED_EXT, attachExt, attachKindOf, attachRefusal, formatBytes } from "../../../../desktop/attach_kinds.ts";
import { COMPUTER, listDir } from "../../../../desktop/fs_browse.ts";
import { PREVIEW_ACTIVITY, isPreviewActivity, previewActivityLabel } from "../../../../desktop/preview_activity.ts";
import { InspectRelay, type InspectCommand } from "../../../../desktop/preview_inspect_relay.ts";
import {
  ARTIFACT_GONE_DOC, VIZ_ARTIFACT_CSP, VIZ_ARTIFACT_KEEP, VIZ_ARTIFACT_MAX_CHARS, VIZ_ARTIFACT_SANDBOX, VIZ_ARTIFACT_TTL_MS, VizArtifactStore,
  artifactFrameDoc, artifactFrameHeaders, artifactShapeProblem, gateVizArtifact,
} from "../../../../desktop/viz_artifact_gate.ts";
import { DEFAULT_MINI_GAMES, SAMPLE_MAX_BYTES } from "../../../../desktop/renderer/viz_build_model.ts";
import { join } from "node:path";

const OUT = join(import.meta.dir, "..", "tests", "fixtures");
const write = (name: string, v: unknown) => Bun.write(join(OUT, name), JSON.stringify(v, null, 2) + "\n");

// ---------- attach_kinds ----------
const extNames = [
  "a.pdf", "a.PDF", "report.docx", "b.xlsx", "c.csv", "d.tsv", "e.pptx", "f.md", "g.markdown", "h.txt", "i.log", "j.rtf",
  "k.json", "l.jsonl", "m.yaml", "n.yml", "o.toml", "p.xml", "q.ini", "r.sql", "s.html", "t.htm", "u.css", "v.svg",
  "w.ts", "x.tsx", "y.js", "z.jsx", "a.mjs", "b.py", "c.rs", "d.go", "e.java", "f.kt", "g.cs", "h.c", "i.h", "j.cpp", "k.hpp",
  "l.rb", "m.php", "n.swift", "o.sh", "p.ps1", "q.bat", "r.png", "s.jpg", "t.jpeg", "u.webp", "v.gif",
  "a.doc", "a.xls", "a.ppt", "a.exe", "a.dll", "a.msi", "a.zip", "a.7z", "a.rar", "A.ZIP",
  "", "noext", ".bashrc", ".gitignore", "a.", "a..", "a.b.", ".", "..", "...", "archive.tar.gz", "x.gz", "x.unknown", "a.b.c.TXT",
  "C:\\Users\\me\\Doc.PDF", "/home/u/notes.md", "dir.d/file", "dir.d\\file", "dir.pdf/file", "dir.pdf\\", "a/b/.hidden", "weird name.docx",
  "x.__proto__", "x.constructor", "x.toString", "x.hasOwnProperty", "x.\u00dcX", "x.\u0130", "file.TSX", "a b.c d",
];
await write("attach_kinds.json", {
  ext_table: Object.entries(ATTACH_EXT).map(([e, i]) => [e, i.kind, i.label, i.extract]),
  refused_table: Object.entries(ATTACH_REFUSED_EXT),
  limits: ATTACH_LIMITS,
  names: extNames.map((n) => ({ name: n, ext: attachExt(n), info: attachKindOf(n), refusal: attachRefusal(n) })),
  bytes: [0, 1, 2, 811, 812, 1023, 1024, 1025, 1280, 1536, 1792, 2048, 5120, 10239, 10240, 10752, 11264, 14540, 1048575, 1048576,
    1310720, 1572864, 3250586, 26214400, 1073741824, 1e12, 0.5, 1.5, 1023.5, "NaN", "Infinity", "-Infinity", -1, -0.5]
    .map((n) => ({ n, out: formatBytes(typeof n === "string" ? Number(n) : n) })),
});

// ---------- fs_browse ----------
type Fs = { dirs: string[]; files: string[]; children: Record<string, string[]>; drives: string[] };
function tree(platform: "win32" | "posix", dirs: string[], files: string[], drives: string[] = []): Fs {
  const win = platform === "win32";
  const children: Record<string, string[]> = {};
  const all = new Set<string>();
  const addParents = (p: string) => {
    let cur = p;
    for (;;) {
      const idx = cur.lastIndexOf(win ? "\\" : "/");
      const parent = win ? (idx <= 2 ? cur.slice(0, 3) : cur.slice(0, idx)) : (idx <= 0 ? "/" : cur.slice(0, idx));
      if (parent === cur) return;
      (children[parent] ??= []);
      if (!children[parent].includes(cur.slice(idx + 1))) children[parent].push(cur.slice(idx + 1));
      if (all.has(parent)) return;
      all.add(parent);
      cur = parent;
    }
  };
  const dset = new Set(dirs);
  for (const d of dirs) { all.add(d); }
  for (const p of [...dirs, ...files]) addParents(p);
  for (const d of all) dset.add(d);
  return { dirs: [...dset].sort(), files: [...files].sort(), children, drives };
}
function runFs(c: { platform: "win32" | "posix"; home: string; want: string | null; allowedRoots?: string[]; fs: Fs }) {
  const ex = new Set([...c.fs.dirs, ...c.fs.files]);
  const dd = new Set(c.fs.dirs);
  const readdir = (p: string): string[] => { const r = c.fs.children[p]; if (!r) throw new Error("EACCES"); return r; };
  return listDir(c.want, {
    platform: c.platform === "win32" ? "win32" : "linux", home: c.home, allowedRoots: c.allowedRoots,
    exists: (p) => ex.has(p), isDir: (p) => dd.has(p), readdir, drives: () => c.fs.drives,
  });
}
const P = (dirs: string[], files: string[] = []) => tree("posix", dirs, files);
const W = (dirs: string[], files: string[] = [], drives: string[] = ["C:\\", "D:\\"]) => tree("win32", dirs, files, drives);
const posixFs = P(
  ["/home/u/proj/.git", "/home/u/proj/src", "/home/u/Zeta", "/home/u/alpha/.git", "/home/u/.config", "/home/u-evil/x", "/home/user", "/etc/ssl", "/tmp", "/srv/data/.git", "/home/u/beta"],
  ["/home/u/afile.txt", "/home/u/proj/README.md", "/etc/passwd"],
);
const winFs = W(
  ["C:\\Users\\me\\proj\\.git", "C:\\Users\\me\\Docs", "C:\\Users\\me\\.cache", "C:\\Users\\me-evil\\x", "C:\\Windows\\System32", "D:\\data\\.git", "D:\\games", "D:\\Alpha", "C:\\.git"],
  ["C:\\Users\\me\\a.txt", "C:\\pagefile.sys"],
);
const posixCases: Array<{ name: string; platform: "posix"; home: string; want: string | null; allowedRoots?: string[]; fs: Fs }> = [
  ["null_lands_home", null], ["empty_lands_home", ""], ["home_exact", "/home/u"], ["root", "/"], ["above_home", "/home"], ["git_dir", "/home/u/proj"],
  ["dotdot", "/home/u/proj/../alpha"], ["trailing_slash", "/home/u/proj/"], ["missing_falls_home", "/nope/none"], ["file_target_falls_home", "/home/u/afile.txt"],
  ["etc", "/etc"], ["double_slash", "/home//u//proj"], ["dot_segments", "/home/./u/./beta"], ["leaf_empty", "/home/u/beta"], ["dotdir_target", "/home/u/.config"],
  ["unreadable_dir", "/home/user"], ["root_git", "/srv/data"],
].map(([name, want]) => ({ name: `posix_${name}`, platform: "posix" as const, home: "/home/u", want: want as string | null, fs: posixFs }));
posixCases.push(
  ...([
    ["managed_outside_snaps", "/etc", ["/home/u"]], ["managed_root_no_parent", "/home/u", ["/home/u"]], ["managed_inside", "/home/u/proj", ["/home/u"]],
    ["managed_sibling_prefix", "/home/u-evil/x", ["/home/u"]], ["managed_null_want", null, ["/home/u/proj"]], ["managed_multi_root", "/srv/data", ["/home/u", "/srv/data"]],
    ["managed_multi_outside", "/tmp", ["/home/u", "/srv/data"]], ["managed_dotdot_escape", "/home/u/../../etc", ["/home/u"]], ["managed_trailing_slash_root", "/home/u", ["/home/u/"]],
    ["managed_missing_in_root", "/home/u/nope", ["/home/u"]], ["managed_root_is_fs_root", "/etc", ["/"]], ["managed_empty_list_unmanaged", "/etc", []],
  ] as Array<[string, string | null, string[]]>).map(([name, want, roots]) => ({ name: `posix_${name}`, platform: "posix" as const, home: "/home/u", want, allowedRoots: roots, fs: posixFs })),
);
const winCases = ([
  ["computer", COMPUTER, undefined], ["computer_managed", COMPUTER, ["D:\\data", "C:\\Users\\me"]], ["null_lands_home", null, undefined], ["drive_root_c", "C:\\", undefined],
  ["drive_root_slash", "C:/", undefined], ["drive_root_d", "D:\\", undefined], ["home_exact", "C:\\Users\\me", undefined], ["forward_slashes", "C:/Users/me/proj", undefined],
  ["dotdot", "C:\\Users\\me\\Docs\\..\\proj", undefined], ["lower_drive", "c:\\Users\\me", undefined], ["missing_falls_home", "Z:\\nope", undefined], ["above_home", "C:\\Users", undefined],
  ["system32", "C:\\Windows\\System32", undefined], ["trailing_backslash", "C:\\Users\\me\\proj\\", undefined], ["file_target", "C:\\Users\\me\\a.txt", undefined],
  ["managed_outside", "D:\\games", ["C:\\Users\\me"]], ["managed_sibling_prefix", "C:\\Users\\me-evil\\x", ["C:\\Users\\me"]], ["managed_root_no_parent", "C:\\Users\\me", ["C:\\Users\\me"]],
  ["managed_inside", "C:\\Users\\me\\proj", ["C:\\Users\\me"]], ["managed_drive_root", "D:\\", ["D:\\"]], ["managed_case", "C:\\users\\me", ["C:\\Users\\me"]],
  ["empty_want", "", undefined], ["d_alpha_sort", "D:\\", undefined], ["git_drive", "C:\\", undefined],
] as Array<[string, string | null, string[] | undefined]>).map(([name, want, roots]) => ({ name: `win32_${name}`, platform: "win32" as const, home: "C:\\Users\\me", want, allowedRoots: roots, fs: winFs }));
const fsCases = [...posixCases, ...winCases].map((c) => ({ ...c, out: runFs(c) }));
await write("fs_browse.json", { computer: COMPUTER, cases: fsCases });

// ---------- preview_activity ----------
const titles = [
  "preview_screenshot", "preview_open: /tmp/app.html", "preview_inspect", "preview_click", "preview_type", "preview_fill", "preview_press", "preview_scroll",
  "Taking a screenshot of the current preview", "screenshot of the preview", "Reviewing the preview", "Inspecting the DOM of the preview", "inspect the preview", "inspecting the dom",
  "Testing the UI", "testing the preview", "edit", "bash: ls", "", "write", "Checking the rendered layout", "Looking at the deck", "Clicking the submit button",
  "PREVIEW_SCREENSHOT", "Preview_Open", "xpreview_open", "preview_opened", "preview_open_", "my_preview_open", "preview-open", "preview_clicker", "preview_click2",
  "preview_screenshot and preview_open", "preview_open then preview_click", "preview_inspect preview_screenshot", "reviewing the preview of preview_open",
  "\u00e9preview_open", "\u00e9preview_open\u00e9", "preview_open\u00e9", "preview_open.", "(preview_open)", "preview_hover", "preview_type_text", "preview_scroll\n", "\tpreview_open",
  "screenshot of the previews", "a screenshot of the preview", "screenshot of the current preview", "inspect the dom", "inspecting the preview", "testing the ui", "Testing the Preview now",
  "\u0130preview_open", "PREVIEW_OPEN\u212a",
];
await write("preview_activity.json", {
  kinds: Object.entries(PREVIEW_ACTIVITY),
  titles: titles.map((t) => ({ t, label: previewActivityLabel(t), is: isPreviewActivity(t) })),
});

// ---------- preview_inspect_relay ----------
type RelayOp =
  | { op: "enqueue"; command: Record<string, string> }
  | { op: "next" }
  | { op: "resolve"; id: string; result: string }
  | { op: "abandon"; id: string; result: string }
  | { op: "stats" };
const rop = {
  enq: (command: Record<string, string>): RelayOp => ({ op: "enqueue", command }),
  next: { op: "next" } as RelayOp,
  res: (id: string, result: string): RelayOp => ({ op: "resolve", id, result }),
  aba: (id: string, result: string): RelayOp => ({ op: "abandon", id, result }),
  stats: { op: "stats" } as RelayOp,
};
const relayScripts: Array<{ name: string; ops: RelayOp[] }> = [
  { name: "round_trip", ops: [rop.enq({ selector: "#app", what: "summary" }), rop.next, rop.stats, rop.res("insp_1", "r1"), rop.stats] },
  { name: "fifo", ops: [rop.enq({ what: "errors" }), rop.enq({ selector: "button" }), rop.next, rop.next, rop.next] },
  { name: "caps", ops: [rop.enq({ selector: "x".repeat(1000), what: "w".repeat(100), action: "a".repeat(50), value: "v".repeat(5000) }), rop.next] },
  { name: "exact_caps", ops: [rop.enq({ selector: "s".repeat(400), what: "w".repeat(40), action: "a".repeat(20), value: "v".repeat(2000) }), rop.next] },
  { name: "just_over_caps", ops: [rop.enq({ selector: "s".repeat(401), what: "w".repeat(41), action: "a".repeat(21), value: "v".repeat(2001) }), rop.next] },
  { name: "action_type", ops: [rop.enq({ action: "type", selector: "#name", value: "y".repeat(5000) }), rop.next] },
  { name: "abandon_queued", ops: [rop.enq({ what: "summary" }), rop.aba("insp_1", "timeout"), rop.next, rop.stats] },
  { name: "abandon_dispatched", ops: [rop.enq({ what: "a" }), rop.next, rop.stats, rop.aba("insp_1", "timeout"), rop.stats, rop.res("insp_1", "late")] },
  { name: "resolve_unknown", ops: [rop.res("nope", "x"), rop.stats] },
  { name: "resolve_twice", ops: [rop.enq({ what: "a" }), rop.res("insp_1", "first"), rop.res("insp_1", "second"), rop.stats] },
  { name: "resolve_while_queued", ops: [rop.enq({ what: "a" }), rop.res("insp_1", "early"), rop.stats, rop.next, rop.stats] },
  { name: "abandon_unknown", ops: [rop.aba("insp_9", "x"), rop.stats] },
  { name: "empty_command", ops: [rop.enq({}), rop.next] },
  { name: "empty_strings", ops: [rop.enq({ selector: "", what: "", action: "", value: "" }), rop.next] },
  { name: "ids_keep_counting", ops: [rop.enq({ what: "a" }), rop.next, rop.res("insp_1", "x"), rop.enq({ what: "b" }), rop.next, rop.res("insp_2", "y"), rop.enq({ what: "c" }), rop.next] },
  { name: "interleaved", ops: [rop.enq({ what: "a" }), rop.enq({ what: "b" }), rop.res("insp_2", "B"), rop.next, rop.aba("insp_1", "A"), rop.next, rop.stats, rop.enq({ what: "c" }), rop.stats] },
  { name: "unicode_bmp", ops: [rop.enq({ selector: "\u00e9".repeat(500), value: "\u20ac".repeat(2500) }), rop.next] },
  { name: "emoji_whole", ops: [rop.enq({ selector: "x".repeat(398) + "\u{1F600}" }), rop.next] },
  { name: "emoji_pairs_even", ops: [rop.enq({ selector: "\u{1F600}".repeat(300) }), rop.next] },
];
async function runRelay(ops: RelayOp[]) {
  const r = new InspectRelay();
  const out: unknown[] = [];
  const promises = new Map<string, Promise<unknown>>();
  for (const o of ops) {
    if (o.op === "enqueue") { const e = r.enqueue(o.command as InspectCommand); promises.set(e.id, e.promise); out.push({ id: e.id }); }
    else if (o.op === "next") out.push({ next: r.next() });
    else if (o.op === "resolve") out.push({ ok: r.resolve(o.id, o.result) });
    else if (o.op === "abandon") { r.abandon(o.id, o.result); out.push({}); }
    else out.push({ stats: r.stats() });
  }
  const none = Symbol("none");
  const delivered: Record<string, unknown> = {};
  for (const [id, p] of promises) { const v = await Promise.race([p, Promise.resolve(none)]); delivered[id] = v === none ? null : v; }
  return { out, delivered };
}
await write("preview_inspect_relay.json", { scripts: await Promise.all(relayScripts.map(async (s) => ({ ...s, ...(await runRelay(s.ops)) }))) });

// ---------- viz_artifact_gate ----------
type Html = string | null | { pre: string; fill: string; n: number; post: string };
const expand = (h: Html): string | null => (h === null || typeof h === "string" ? h : h.pre + h.fill.repeat(h.n) + h.post);
type Scan = "pass" | "none" | "throw" | { block: boolean; reason: string };
const doc = (len: number): Html => ({ pre: "<div>", fill: "x", n: len - 11, post: "</div>" });
const gateInputs: Array<{ name: string; html: Html; scan: Scan }> = [
  { name: "clean", html: "<div>hi</div>", scan: "pass" },
  { name: "clean_body", html: "<html><body>x</body></html>", scan: "pass" },
  { name: "canvas", html: "<canvas id=c></canvas>", scan: "pass" },
  { name: "tag_case", html: "<BODY>x", scan: "pass" },
  { name: "tag_boundary_ok", html: "<div class=a>", scan: "pass" },
  { name: "tag_word_boundary_bad", html: "<divx>", scan: "pass" },
  { name: "tag_word_boundary_underscore", html: "<div_>", scan: "pass" },
  { name: "tag_end_of_input", html: "<svg", scan: "pass" },
  { name: "no_tag", html: "just some words", scan: "pass" },
  { name: "tag_unlisted", html: "<p>hello</p>", scan: "pass" },
  { name: "null_html", html: null, scan: "pass" },
  { name: "empty", html: "", scan: "pass" },
  { name: "whitespace", html: "  \n\t ", scan: "pass" },
  { name: "nbsp_only", html: "\u00a0\u00a0", scan: "pass" },
  { name: "ideographic_space_only", html: "\u3000", scan: "pass" },
  { name: "exactly_max", html: doc(VIZ_ARTIFACT_MAX_CHARS), scan: "pass" },
  { name: "one_over_max", html: doc(VIZ_ARTIFACT_MAX_CHARS + 1), scan: "pass" },
  { name: "emoji_units_over", html: { pre: "<div>", fill: "\u{1F600}", n: 128_000, post: "</div>" }, scan: "pass" },
  { name: "emoji_units_ok", html: { pre: "<div>", fill: "\u{1F600}", n: 127_990, post: "</div>" }, scan: "pass" },
  { name: "scan_block_reason", html: "<div>x</div>", scan: { block: true, reason: "bidi-control at 120" } },
  { name: "scan_block_no_reason", html: "<div>x</div>", scan: { block: true, reason: "" } },
  { name: "scan_allow_with_reason", html: "<div>x</div>", scan: { block: false, reason: "note" } },
  { name: "scan_throws", html: "<div>x</div>", scan: "throw" },
  { name: "scan_none", html: "<div>x</div>", scan: "none" },
  { name: "shape_beats_scan_throw", html: "nope", scan: "throw" },
  { name: "padded_ok", html: "   <script>1</script>  ", scan: "pass" },
];
const gateCases = [];
for (const c of gateInputs) {
  let scanned = 0;
  const scan = async (_t: string) => {
    scanned++;
    if (c.scan === "pass") return { block: false, reason: "" };
    if (c.scan === "throw") throw new Error("dead");
    if (c.scan === "none") return undefined as never;
    return c.scan;
  };
  const html = expand(c.html);
  const out = await gateVizArtifact(html === null ? undefined : html, scan);
  gateCases.push({ name: c.name, html: c.html, scan: c.scan, shape: artifactShapeProblem(html === null ? undefined : html), out, scanned });
}
const scriptedStore = (ops: Array<Record<string, unknown>>) => {
  let now = 0, n = 0;
  const s = new VizArtifactStore(() => now, () => `id-${++n}`);
  return ops.map((o) => {
    if (o.op === "time") { now = o.t as number; return {}; }
    if (o.op === "put") return { id: s.put(o.html as string) };
    if (o.op === "get") return { html: s.get(o.id as string) };
    return { dropped: s.drop(o.id as string) };
  });
};
const T = VIZ_ARTIFACT_TTL_MS;
const storeScripts: Array<{ name: string; ops: Array<Record<string, unknown>> }> = [
  { name: "basic", ops: [{ op: "put", html: "<div>a</div>" }, { op: "get", id: "id-1" }, { op: "get", id: "nope" }, { op: "drop", id: "id-1" }, { op: "get", id: "id-1" }, { op: "drop", id: "id-1" }] },
  { name: "ttl_exact_kept", ops: [{ op: "put", html: "a" }, { op: "time", t: T }, { op: "get", id: "id-1" }] },
  { name: "ttl_plus_one_gone", ops: [{ op: "put", html: "a" }, { op: "time", t: T + 1 }, { op: "get", id: "id-1" }] },
  { name: "ttl_sweep_on_put", ops: [{ op: "put", html: "a" }, { op: "time", t: T + 1 }, { op: "put", html: "b" }, { op: "get", id: "id-1" }, { op: "get", id: "id-2" }] },
  { name: "ttl_staggered", ops: [{ op: "put", html: "a" }, { op: "time", t: 1000 }, { op: "put", html: "b" }, { op: "time", t: T + 500 }, { op: "get", id: "id-1" }, { op: "get", id: "id-2" }, { op: "time", t: T + 1001 }, { op: "get", id: "id-2" }] },
  { name: "now_before_ttl", ops: [{ op: "time", t: 5 }, { op: "put", html: "a" }, { op: "get", id: "id-1" }] },
  { name: "drop_then_put", ops: [{ op: "put", html: "a" }, { op: "drop", id: "id-1" }, { op: "put", html: "b" }, { op: "get", id: "id-2" }] },
  { name: "empty_get", ops: [{ op: "get", id: "" }, { op: "drop", id: "" }] },
  { name: "cap_evicts_oldest", ops: [] },
  { name: "cap_exact", ops: [] },
  { name: "cap_after_drop", ops: [] },
  { name: "cap_ttl_then_cap", ops: [] },
];
for (let i = 1; i <= VIZ_ARTIFACT_KEEP + 1; i++) storeScripts[8].ops.push({ op: "put", html: `<div>${i}</div>` });
for (let i = 1; i <= VIZ_ARTIFACT_KEEP + 1; i++) storeScripts[8].ops.push({ op: "get", id: `id-${i}` });
for (let i = 1; i <= VIZ_ARTIFACT_KEEP; i++) storeScripts[9].ops.push({ op: "put", html: `<div>${i}</div>` });
for (let i = 1; i <= VIZ_ARTIFACT_KEEP; i++) storeScripts[9].ops.push({ op: "get", id: `id-${i}` });
for (let i = 1; i <= VIZ_ARTIFACT_KEEP; i++) storeScripts[10].ops.push({ op: "put", html: `<div>${i}</div>` });
storeScripts[10].ops.push({ op: "drop", id: "id-3" }, { op: "put", html: "<div>x</div>" }, { op: "get", id: "id-1" }, { op: "get", id: "id-2" }, { op: "get", id: "id-3" }, { op: "put", html: "<div>y</div>" }, { op: "get", id: "id-1" }, { op: "get", id: "id-2" });
for (let i = 1; i <= 10; i++) storeScripts[11].ops.push({ op: "time", t: i }, { op: "put", html: `<div>${i}</div>` });
storeScripts[11].ops.push({ op: "time", t: T + 5 }, { op: "put", html: "z" });
for (let i = 1; i <= 11; i++) storeScripts[11].ops.push({ op: "get", id: `id-${i}` });
const frameHtmls = [
  "<div>hi</div>", "", `<div>"></iframe><script>parent.x=1</script>&amp;</div>`, "a&b", "a\"b", "<<>>", "&&&&", "&amp;&lt;", "it's", "line1\nline2\ttab", "\u00e9\u20ac\u{1F600}", "'single'", "<!-- c -->", "&quot;", "\u2028\u2029",
];
await write("viz_artifact_gate.json", {
  consts: { csp: VIZ_ARTIFACT_CSP, sandbox: VIZ_ARTIFACT_SANDBOX, max_chars: VIZ_ARTIFACT_MAX_CHARS, ttl_ms: VIZ_ARTIFACT_TTL_MS, keep: VIZ_ARTIFACT_KEEP, gone_doc: ARTIFACT_GONE_DOC },
  headers: Object.entries(artifactFrameHeaders()),
  gate_cases: gateCases,
  store_scripts: storeScripts.map((s) => ({ ...s, out: scriptedStore(s.ops) })),
  frames: frameHtmls.map((h) => ({ html: h, out: artifactFrameDoc(h) })),
});
await write("viz_samples.json", { max_bytes: SAMPLE_MAX_BYTES, samples: DEFAULT_MINI_GAMES.map((g) => g.sample) });
console.log("wrote fixtures to", OUT);

// ---------- modules with their own case file ----------
await import("./cases_ooxml_text.ts");
await import("./cases_preview_pick.ts");
