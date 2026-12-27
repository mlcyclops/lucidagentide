// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden pairs for native/crates/lucid-ui/src/areas/chat/composer/kinds.rs and tray.rs, from the real TS.
// Run: bun (or node) native/fixtures/lucid-ui/chat/gen_kinds.ts
import { writeFileSync } from "node:fs";
import { ATTACH_EXT, ATTACH_REFUSED_EXT, attachExt, attachKindOf, attachRefusal, formatBytes } from "../../../../desktop/attach_kinds.ts";
import { chipTip, effectivePolicy, folderDropNote, isHiddenPath, isRoutedImage, missingFilesNote, viewOfName } from "../../../../desktop/renderer/attach_ui.ts";

const names = [
  ...Object.keys(ATTACH_EXT).map((e) => `file.${e}`), ...Object.keys(ATTACH_REFUSED_EXT).map((e) => `x.${e}`),
  "README", ".env", "a.", "Report.PDF", "dir/sub.d/notes", "C:\\Users\\me\\Plan.DOCX", "photo.HEIC", "archive.tar.gz", "weird.ExT", "",
];
const bytes = [0, 1, 812, 1023, 1024, 1280, 1331, 10239, 10240, 14540, 524288, 1048575, 1048576, 3250585, 26214400, 26214401, 1073741824];
const policies = [
  null, { enabled: true, files: 10, bytes: 26214400, retentionDays: 7 }, { enabled: true, files: 50, bytes: 1e12, retentionDays: 30 },
  { enabled: true, files: 3.7, bytes: 1048576.9, retentionDays: 0 }, { enabled: false, files: 10, bytes: 1000, retentionDays: 7 },
  { enabled: true, files: 0, bytes: 1000, retentionDays: 2 }, { enabled: true, files: -2, bytes: -5, retentionDays: -1 },
];
const routed: [string, string][] = [["a.png", "image/png"], ["a", "image/jpeg"], ["a.svg", "image/svg+xml"], ["a.heic", "image/heic"], ["a.txt", "image/png"], ["A.JPG", "IMAGE/JPEG"]];
const hidden = ["a/b.txt", ".git/config", "x/.env", "a/./b", ".", "src\\.cache\\x"];
const st = { id: "att_1", name: "report.pdf", ext: "pdf", kind: "pdf", label: "PDF document", bytes: 1331, stagedPath: "/s/report.pdf", chars: 1234567, truncated: true };
const tips = [
  { v: viewOfName("notes.txt", 812), days: 7 },
  { v: viewOfName("notes.txt", 812, "/home/me/notes.txt"), days: 1 },
  { v: { ...viewOfName("bad.exe", 2048), state: "blocked", reason: "Programs cannot be attached." }, days: 7 },
  { v: { ...viewOfName("x|y.md", 5), state: "blocked" }, days: 7 },
  { v: { ...st, state: "ready", sourcePath: "/u/report.pdf", pages: 12, hiddenRemoved: 1 }, days: 7 },
  { v: { ...st, state: "ready", truncated: false, chars: 1, hiddenRemoved: 3 }, days: 2 },
  { v: { name: "pick.html", display: "div#main > p", ext: "html", kind: "web", label: "HTML page", bytes: 99, state: "ready", chars: 10 }, days: 7 },
  { v: { name: "lane.ts", ext: "ts", kind: "code", label: "TypeScript source", bytes: 300, state: "sent" }, days: 7 },
  { v: { name: "s.csv", ext: "csv", kind: "sheet", label: "CSV spreadsheet", bytes: 30, state: "sending", stagedPath: "/c", chars: 0, truncated: false }, days: 7 },
];
const out = {
  names: names.map((name) => ({ name, ext: attachExt(name), kind: attachKindOf(name), refusal: attachRefusal(name) })),
  bytes: bytes.map((n) => ({ n, out: formatBytes(n) })),
  policy: policies.map((p) => ({ in: p, out: effectivePolicy(p as never) })),
  routed: routed.map(([name, mime]) => ({ name, mime, out: isRoutedImage(name, mime) })),
  hidden: hidden.map((p) => ({ p, out: isHiddenPath(p) })),
  tips: tips.map(({ v, days }) => ({ v, days, out: chipTip(v as never, days) })),
  missing: [0, 1, 2, 1500].map((n) => ({ n, out: missingFilesNote(n) })),
  folderDrop: [[0, true], [1, true], [3, true], [1, false], [2, false]].map(([n, f]) => ({ n, f, out: folderDropNote(n as number, f as boolean) })),
};
writeFileSync(new URL("./kinds.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
