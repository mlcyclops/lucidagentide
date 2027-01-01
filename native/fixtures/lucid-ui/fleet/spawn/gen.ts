// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Golden values for the Rust port of desktop/git_url.ts and spoke_prefs.ts.
// Run from the repo root: bun native/fixtures/lucid-ui/fleet/spawn/gen.ts
import { gitAuthHint, parseGitRemote, providerLabel } from "../../../../../desktop/git_url.ts";
import { fleetModelOptions, spawnModelDefault } from "../../../../../desktop/renderer/spoke_prefs.ts";

const urls = [
  "https://github.com/acme/widgets.git", "http://gitlab.com/g/s/t", "HTTPS://GitHub.com/A/B.GIT", "https://u:p@github.com/a/b",
  "https://github.com:8443/a/b", "https://github.com:/a/b", "https://x/a", "https://github.com/a/.git", "https://github.com//a//b//",
  "ssh://git@host.example:22/x/y.git", "ssh://host/x", "git@github.com:acme/widgets.git", "github.com:acme/w", "git@gitlab.example.com:2222:team/app",
  "git@gitlab.example.com:2222/team/app", "git@a.b:/abs", "a.b:c", "a..b:c", "user@a.b:x?y#z", "x@@a.b:c", " https://bitbucket.org/t/a ",
  "https://dev.azure.com/o/p/_git/r", "https://foo.visualstudio.com/p/_git/r", "https://code.example/t/a", "https://mygithub.com/a/b",
  "https://a.github.io/x/y", "https://gitlab/x/y", "C:\\src\\repo", "D:/work/repo", "/home/me/r", "localhost:repo.git", "", "words here",
  "https://github.com/", "https://github.com/a?b/c", "ssh://git@ssh.dev.azure.com/v3/org/project/repo", "git@a.b:12", "git@a.b:12:",
  "https://evil.example\\@github.com/a/b", "https://evil.example?@github.com/a/b", "https://evil.example#@github.com/a/b",
  "https://github.com./a/b", "https://127.1/a/b", "https://github.com/a/b?tab=readme#x",
];
const out = urls.map((u) => {
  const r = parseGitRemote(u);
  return `${u}\t${r ? `${r.host}|${r.scheme}|${providerLabel(r.provider)}|${r.repo}|${r.owner}|${gitAuthHint(r)}` : "null"}`;
});
await Bun.write(new URL("./git_url_golden.tsv", import.meta.url), out.join("\n") + "\n");

const opts = [
  { value: "xai/grok-4.7", label: "Grok 4.7" }, { value: "xai-oauth/grok-4.7", label: "Grok 4.7" }, { value: "anthropic/opus", label: "Opus" },
  { value: "plain" }, { value: "my-route/x", label: "Dup" }, { value: "other-route/y", label: "Dup" }, { value: "z", label: "  " },
];
const cases: [string, string][] = [["", ""], ["anthropic/opus", ""], ["gone/m", "xai/grok-4.7"], ["xai/grok-4.7", "xai-oauth/grok-4.7"], ["", "master/m"], [" plain ", " x "]];
const m = {
  labels: fleetModelOptions(opts).map((o) => [o.value, o.label]),
  defaults: cases.map(([r, ma]) => [r, ma, spawnModelDefault(opts, r, ma)]),
  empty: spawnModelDefault([], "", ""),
};
await Bun.write(new URL("./models_golden.json", import.meta.url), JSON.stringify(m, null, 1) + "\n");
