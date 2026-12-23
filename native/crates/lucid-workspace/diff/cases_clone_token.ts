// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for the token rules of desktop/workspace.ts, desktop/git_url.ts and
// desktop/renderer/clone_token_host.ts (ADR-0846), `patHost` first:
//   bun native/crates/lucid-workspace/diff/cases_clone_token.ts
// Run it in a tree holding the source PORTING.md names. Addresses are fixed text; nothing is dialed.

import { desktop, emit, rec } from "./lib.ts";

// Imported here: the source tree is found at run time.
const ws = await import(desktop("workspace"));
const gu = await import(desktop("git_url"));
const form = await import(desktop("renderer/clone_token_host"));

let seed = 846;
const next = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
const pick = <T>(xs: T[]): T => xs[next(xs.length)]!;
const many = <T>(max: number, f: () => T): T[] => Array.from({ length: next(max) }, f);

const schemes = ["https://", "https://", "https://", "HTTPS://", "Https://", "http://", "ssh://", "git@", "git://", "", " https://", "https:/", "https:///"];
const users = ["", "", "", "u@", "u:p@", "a@b@", "x-access-token:t@", "%40@"];
const hosts = [
  "github.com", "GitHub.com", "api.github.com", "github.example.org", "gitlab.com", "gitlab.example.org", "dev.azure.com", "acme.visualstudio.com", "a.b.visualstudio.com", "visualstudio.com",
  "example.org", "Example.ORG", "git.example.org", "git-example.org", "git_srv.example.org", "example.org.", "127.0.0.1", "127.1", "0x7f.1", "2130706433", "[::1]", "[0:0::1]", "[::FFFF:1.2.3.4]",
  "b\u00fccher.example", "xn--bcher-kva.example", "ex%61mple.org", "ex%2eample.org", "exa mple.org", "exa\tmple.org", "a..b", "-oProxy=x", "h", "", "xn--", "\uff47ithub.com", "g\u0130thub.com", "a_b", "1.2.3.4.5",
];
const ports = ["", "", "", ":443", ":80", ":8443", ":0443", ":65536", ":x", ":"];
const paths = ["/acme/widget", "/acme/widget.git", "/o/p/_git/r", "/", "", "/a", "?q/w", "#f/w", "\\w", "/a b", ":acme/widget", "/w?x=1#y", "/%2e%2e/w", "//w", "/a/../b", "/\u0001", "/x\u00a0"];
const address = () => (next(12) === 0
  ? many(6, () => pick([...schemes, ...users, ...hosts, ...ports, ...paths])).join("")
  : pick(schemes) + pick(users) + pick(hosts) + pick(ports) + pick(paths));

const parsed = (u: string) => {
  const r = gu.parseGitRemote(u);
  return r && { host: r.host, scheme: r.scheme, repo: r.repo, owner: r.owner };
};
const typedHosts = ["", "example.org", "Example.ORG", " example.org ", "example.org:8443", "github.com", "[::1]", "127.0.0.1", "b\u00fccher.example"];
const tokens = ["", " ", "tok1", " tok2 ", "Ab/c+d="];

const hostsCases = [];
for (let i = 0; i < 1000; i++) {
  const url = address();
  const pat = pick(tokens);
  // The host the form binds to this address, or one it was typed for elsewhere.
  const patHost = next(3) === 0 ? pick(typedHosts) : form.tokenHost(url) ?? pick(typedHosts);
  const typed = ws.typedCloneToken(url, pat, patHost || undefined);
  hostsCases.push(rec({ url, pat, patHost }, {
    tokenHost: form.tokenHost(url),
    remote: parsed(url),
    typed: { token: typed.token ?? null, refuse: typed.refuse ?? null, note: typed.note ?? null },
    general: ws.generalTokenHost(url),
  }));
}

const envNames = ["GITHUB_TOKEN", "GH_TOKEN", "LUCID_GITHUB_TOKEN", "GITLAB_TOKEN", "LUCID_GITLAB_TOKEN", "AZURE_DEVOPS_EXT_PAT", "AZURE_DEVOPS_PAT", "SYSTEM_ACCESSTOKEN", "LUCID_AZURE_DEVOPS_TOKEN", "LUCID_GIT_PAT"];
const named = ["GH_HOST", "GITHUB_SERVER_URL", "CI_SERVER_URL", "SYSTEM_COLLECTIONURI"];
const namedValues = ["", " ", "github.example.org", "https://github.example.org", "https://GitHub.com", "http://git.example.org:8443/x", "https://dev.azure.com/acme/", "git.example.org:443", "not a host", "::"];
const savedHosts = ["git.example.org", "git-example.org", "git_srv.example.org", "example.org", "github.com", "127.0.0.1", "gitlab.example.org", "acme.visualstudio.com"];
const chosen = [];
for (let i = 0; i < 1000; i++) {
  const host = pick(savedHosts);
  const url = next(6) === 0 ? address() : pick(["https://", "https://", "http://", "git@"]) + pick([host, host, host.toUpperCase(), pick(hosts)]) + pick(["", "", ":8443", ":443"]) + pick(["/a/b", "/a/b.git", ":a/b"]);
  const env: Record<string, string> = {};
  for (let k = next(5); k > 0; k--) env[pick(envNames)] = pick(["t1", "t2", "", "  ", " t3 "]);
  for (let k = next(3); k > 0; k--) env[pick(named)] = pick(namedValues);
  if (next(2)) env[gu.gitTokenEnvName(host)] = pick(["saved", "", " s2 "]);
  if (next(3) === 0) env[gu.gitSavedHostEnvName(host)] = pick([host, `${host}:8443`, "other.example.org", "", host.toUpperCase()]);
  if (next(3) === 0) env[gu.gitLabelHostEnvName(host)] = pick([host, "git.example.org", ""]);
  const given = pick([undefined, "", "inline"]);
  chosen.push(rec({ url, env, given: given ?? null }, {
    token: ws.hostTokenForUrl(url, env),
    resolved: ws.resolveCloneToken(url, given, env),
    note: ws.savedTokenNote(url, env) || null,
  }));
}

const commands = [];
for (let i = 0; i < 300; i++) {
  const url = pick(["https://", "http://", "HTTPS://"]) + pick(users) + pick(["example.org", "Example.ORG", "[::1]", "127.0.0.1", "github.com"]) + pick(["", ":443", ":80", ":8443"]) + pick(["/a/b", "/a/b.git", "/a/b/", "/"]);
  const token = pick([null, "", "tok1", "Ab/c+d="]);
  const base: Record<string, string> = next(2) ? { GIT_CONFIG_COUNT: pick(["", "0", "1", "7", " 2", "3x", "-4", "x", "+5"]) } : {};
  commands.push(rec({ url, token, base }, ws.cloneCommand(url, "/dst", token, base)));
}

const labels = ["", "Git token (example.org)", "GitHub token (GitHub.com) ", "(a) (b.c)", "x (a b)", "x ()", "x (a)b", "((x))", "x (\u00e9)", "x (a_b-1.c)\n"];
const hints = ["", "fatal: Authentication failed for 'https://example.org/a.git'", "remote: Repository not found", "git@h: Permission denied (publickey).", "Host key verification failed.", "batch mode", "fatal: could not read Username", "error: 403", "  plain  ", "x".repeat(500), "passphrase", "The requested URL returned error: 301", "returned error: 3020", "unable to update url base from redirection"];
const texts = [
  ...labels.map((l) => rec({ kind: "label", text: l }, gu.hostFromLabel(l))),
  ...hints.flatMap((h) => [false, true].flatMap((had) => [false, true].map((ssh) => rec({ kind: "hint", text: h, had, ssh }, ws.cloneErrorHint(h, had, ssh))))),
  ...hints.map((h) => rec({ kind: "redirect", text: h }, ws.gitSawRedirect(h))),
];

emit("clone_token", { patHost: hostsCases, chosen, commands, texts });
