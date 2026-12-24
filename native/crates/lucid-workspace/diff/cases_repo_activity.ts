// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for harness/brief/repo_activity.ts:
//   bun native/crates/lucid-workspace/diff/cases_repo_activity.ts
// Run it in a tree holding the source PORTING.md names.
// Left out, because the port is stricter there (its own tests cover it): remote URLs with user info,
// a query or a fragment in the annex, and URLs only the stricter parse rejects.

import { desktop, emit, rec } from "./lib.ts";

const ra = await import(desktop("../harness/brief/repo_activity"));

let seed = 162;
const next = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
const pick = <T>(xs: T[]): T => xs[next(xs.length)]!;
const many = <T>(max: number, f: () => T): T[] => Array.from({ length: next(max) }, f);

const urlParts = ["https://", "http://", "ssh://", "SSH://", "git@", "git://", "", "github.com", "GitHub.com", "code.github.com", "xgithub.com", "gitlab.com", ":", ":22", "/", "o", "team/sub", "r", ".git", ".GIT", " ", "git@", "a b", "\u00e9", "\n"];
const urls = ["", " ", "not a url", "https://github.com/a/b.git/", "git@github.com:a/b.git", "ssh://git@host:2222/a/b", "/srv/repo"];
for (let i = 0; i < 300; i++) urls.push(many(8, () => pick(urlParts)).join(""));
const hosts = ["github.com", "GitHub.com", "code.github.com", "xgithub.com", "gitlab.com", "h\u00f6st", ""];
const paths = ["", "o/r", "o/r.git", "o/r.GIT/", "a//b///c", "team/sub/proj.git", ".git", "r", "o/ r ", "o\nr"];
for (let i = 0; i < 700; i++) {
  const scp = next(4) === 0;
  urls.push(scp
    ? pick(["git@", "u@", "", " git@"]) + pick(hosts) + pick([":", ""]) + pick(paths)
    : pick(["https://", "HTTP://", "ssh://", "git://", "file://"]) + pick(["", "git@", "u:p@"]) + pick(hosts) + pick(["", ":22", ":x"]) + pick(["/", ""]) + pick(paths));
}
// A URL with "://" that is not the scheme form, or a host holding "@", is blank in the port.
const schemeForm = /^(?:https?|ssh):\/\/(?:[^/]*@)?(\[[^\]/]+\]|[^/:@]+)(?::\d+)?\/(.+)$/i;
const remotes = urls
  .filter((u) => !(u.includes("://") && !schemeForm.test(u.trim())) && !ra.parseRemoteUrl(u).host.includes("@"))
  .map((u) => rec(u, ra.parseRemoteUrl(u)));

const words = ["[x](y)", "![p](z)", "https://e.example/a", "www.a.example", "WWW.b", "a@b.example", "\\n", "]", "[", "", "a", "b c", "Ship v2", "`x`", "```", "<img src=x>", "a|b", "&amp;", "\u001f", "\t", "\r", "\u00a0", "\ufeff", "\u{1F600}", "\u00e9", "[skip ci]", "(x)", "# h", "P-SHARE.RELAY1", "ADR-0700", "Merge pull request #4 from a/b", "merge branch 'x'", "Merged", "x".repeat(30)];
const text = () => many(5, () => pick(words)).join(pick(["", " ", "  "]));
const cleans = [];
for (let i = 0; i < 500; i++) {
  const s = text() + text(), max = pick([1, 2, 5, 12, 40, 60, 140]);
  cleans.push(rec({ s, max }, ra.clean(s, max)));
}

const logLine = () => pick(["", "  ", "bad line", [pick(["a1", "b2", "c3", " d4 "]), text(), "2026-07-05", text()].join("\x1f"), ["e5", "x", "y"].join("\x1f")]);
const log = () => many(6, logLine).join("\n");
const commits = Array.from({ length: 150 }, () => { const l = log(); return rec(l, ra.parseCommits(l)); });

const value = () => pick([undefined, null, true, false, 0, 1, 7, 12, -3, "", "5", "0x10", " 8 ", "abc", "MERGED", "open", "2026-07-05T09:00:00Z", "\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}", [], [3], ["a", null], {}, { login: "ada" }, { login: 5 }, { x: 1 }, "P-SHARE.RELAY1: thing", "Add auth"]);
const pr = () => pick([null, 3, "x", Object.fromEntries(["number", "title", "author", "state", "url", "updatedAt", "mergedAt", "updated_at"].map((k) => [k, value()]))]);
const prJson = () => pick(["", " ", "{}", "{not json", "null", JSON.stringify(many(5, pr)), JSON.stringify(many(5, pr))]);
const prs = Array.from({ length: 250 }, () => { const j = prJson(); return rec(j, ra.parsePrJson(j)); });

const numLine = () => pick(["", "junk", `${next(200)}\t${next(50)}\tsrc/a${next(4)}.ts`, "-\t-\tlogo.png", "-\t3\tb", `${next(9)}\t0\tsrc/{old => new}/x.ts`, "1\t1\told.ts => new.ts", " 2\t2\tpad \r"]);
const stLine = () => pick(["", "M\tsrc/a1.ts", "A\tnew.ts", "D\tgone.bin", "D\tsrc/a2.ts", "R100\told\tnew", "X\tq", "D12\ta\tb"]);
const raw = () => ({
  label: pick(["widgets", "docs", "a|b"]), path: "/repos/w",
  remoteUrl: pick(["", "https://github.com/acme/widgets.git", "git@gitlab.com:t/p.git", "/srv/bare"]),
  fetchOk: next(2) === 0, ...(next(2) ? { fetchReason: pick(["", "could not resolve host", text()]) } : {}),
  branchLogs: many(4, () => ({ branch: pick(["main", "origin/x", "a`b"]), remote: next(2) === 0, log: log() })),
  numstat: many(6, numLine).join("\n"), nameStatus: many(4, stLine).join("\n"),
  prJson: next(4) === 0 ? undefined : prJson(),
  prStatus: pick(["ok", "ok", "ok", "skipped-off", "skipped-nonhub", "skipped-unauthed", "error"]),
  ...(next(8) === 0 ? { notRead: pick(["", "not a git repository", text()]) } : {}),
  ...(next(3) === 0 ? { gaps: many(4, () => ({ what: pick(["branches", "log", "diff", "diff"]), text: pick(["the line totals: x", text()]) })) } : {}),
});
const builds = [];
const annexes = [];
const folds = [];
const item = () => ({ title: pick(["P-SHARE.RELAY1 (ADR-0700): x", "ADR-0700", "nothing"]), source: "PROGRESS.md", ...(next(2) ? { detail: "d" } : {}) });
for (let i = 0; i < 150; i++) {
  const raws = many(4, raw);
  const acts = raws.map((r) => ra.buildRepoActivity(r));
  for (const [k, r] of raws.entries()) builds.push(rec(r, acts[k]));
  const perBranch = pick([1, 3, 12]), periodDays = pick([0, 1, 7]);
  annexes.push(rec({ raws, perBranch, periodDays }, ra.renderRepoActivityAnnex(acts, { perBranch, periodDays })));
  const update = { label: "w", recentlyShipped: many(3, item), loadBearingDependencies: [], techDebt: [], upcomingDecisions: many(2, item), risks: [] };
  const perRepo = pick([1, 12]);
  folds.push(rec({ raws, update, perRepo }, ra.foldActivity(update, acts, 7, { perRepo })));
}

const addressParts = ["https://", "HTTPS://", "http://", "ssh://", "SSH://", "git://", "file://", "git@", "u@", "u:p@", "@", "%40", "%2F", "example.com", "[::1]", "-x", "a_b", "h", "C:", "C:\\", ":", "::", "//", "/", ":22", ":x", "a/b.git", "?q=1", "#f", " ", "\t", "\u00a0", "\ufeff", "\u00e9", "ext::", "~", "..", "+", ";", "!"];
const addresses = [];
for (let i = 0; i < 800; i++) {
  const url = next(2) ? many(8, () => pick(addressParts)).join("") : pick(["https://", "ssh://", "", "git@", "u:p@"]) + pick(["", "u@", "u:p@", "a.b+c-d@"]) + pick(["example.com", "[::1]", "h", "C"]) + pick(["", ":22", ":"]) + pick(["/a/b.git", "a/b", "/", "", "//x", "/a?b#c", "/a b"]);
  addresses.push(rec(url, ra.remoteAddress(url)));
}
const errParts = ["fatal: ", "error: ", "remote: ", "warning: ", "hint: ", "ssh: ", "unable to access ", "'https://u:p@h.example/x?y=1': ", "https://h.example/a.git", "ssh://git@h/a", "git@h.example: ", "Permission denied (publickey).", "Host key verification failed.", "unable to get password from user", "The requested URL returned error: ", "301", "302", "404", "308", " ", "\n", "\r\n", "\"", "'", ":", ",", ".", "@", "a@b@c", "x", "@ ", "://", "Could not resolve host: h", "\u00e9"];
const reasons = [];
for (let i = 0; i < 800; i++) {
  const err = many(10, () => pick(errParts)).join(""), shown = pick(["", "https://shown.example/a.git", "(address not shown)"]);
  reasons.push(rec({ err, shown }, ra.plainReason(err, shown)));
}

emit("repo_activity", { remotes, cleans, commits, prs, builds, annexes, folds, addresses, reasons });
