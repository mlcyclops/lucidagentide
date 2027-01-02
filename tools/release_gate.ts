// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/release_gate.ts - whether a commit may be built as a release of the Rust app. release-rust.yml runs it
// first, and nothing is built when it refuses. It reads the commit over the API, so the rules are those of the
// branch the workflow was started on, whatever the commit holds.
//
//   SHA=<commit> DRY_RUN=true GITHUB_REPOSITORY=<owner/name> GITHUB_TOKEN=<token> bun tools/release_gate.ts
//
// An answer it cannot get ends it with an error: no answer is never "yes".

import { appendFileSync } from "node:fs";

/** GET of a path below `repos/<owner>/<name>/`; null when there is no such thing. */
export type Api = (path: string) => Promise<any>;

/** The jobs that must have passed on the commit, in a run that tests everything. */
export const CHECKS: readonly (readonly [workflow: string, job: string])[] = [
  ["rust-app.yml", "fmt, clippy, test, doc (linux-x64)"],
  ["rust-app.yml", "fmt, clippy, test, doc (macos-arm64)"],
  ["rust-app.yml", "fmt, clippy, test, doc (windows-x64)"],
  ["engine-tests.yml", "tsc, bun test (linux-x64)"],
];

const STABLE = /^\d+\.\d+\.\d+$/;

function higher(a: string, b: string): boolean {
  const [x, y] = [a, b].map((v) => v.split(".").map(Number)) as [number[], number[]];
  for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i]! > y[i]!;
  return false;
}

async function file(api: Api, path: string, sha: string): Promise<string | null> {
  const found = await api(`contents/${path}?ref=${sha}`);
  return found ? Buffer.from(found.content, "base64").toString("utf8") : null;
}

async function releasedVersion(api: Api): Promise<string | null> {
  let newest: string | null = null;
  for (let page = 1; ; page++) {
    const releases: { tag_name: string; draft: boolean; prerelease: boolean }[] = await api(`releases?per_page=100&page=${page}`);
    for (const r of releases) {
      const v = r.tag_name.replace(/^v/, "");
      if (!r.draft && !r.prerelease && r.tag_name.startsWith("v") && STABLE.test(v) && (!newest || higher(v, newest))) newest = v;
    }
    if (releases.length < 100) return newest;
  }
}

/** What the newest full run that has the job says about it. */
async function conclusion(api: Api, sha: string, workflow: string, job: string): Promise<string> {
  const runs = (await api(`actions/workflows/${workflow}/runs?head_sha=${sha}&per_page=100`))?.workflow_runs ?? [];
  for (const run of runs) {
    // A run for a pull request tests only what the pull request changes, and on a merge of it, not on the commit.
    if (run.event !== "push" && run.event !== "workflow_dispatch") continue;
    const jobs = (await api(`actions/runs/${run.id}/jobs?per_page=100`))?.jobs ?? [];
    const found = jobs.find((j: { name: string; conclusion: string | null }) => j.name === job && j.conclusion !== "skipped");
    if (found) return found.conclusion ?? "not finished";
  }
  return "no full run";
}

export async function gate(api: Api, sha: string, dryRun: boolean): Promise<{ version: string; refusals: string[] }> {
  if (!/^[0-9a-f]{40}$/.test(sha)) return { version: "", refusals: [`"${sha}" is not a full commit id`] };
  const refusals: string[] = [];

  const version = (await file(api, "desktop/version.ts", sha))?.match(/^export const APP_VERSION = "([^"]*)"/m)?.[1] ?? "";
  const manifest = await file(api, "desktop/package.json", sha);
  if (!STABLE.test(version)) refusals.push(`desktop/version.ts names "${version}", not a version like 1.2.3`);
  else {
    if (!manifest || JSON.parse(manifest).version !== version) refusals.push(`desktop/package.json does not name ${version}`);
    const released = await releasedVersion(api);
    if (!released) refusals.push("no released version was found to compare with");
    else if (!higher(version, released)) refusals.push(`version ${version} is not higher than the released ${released}`);
    const refs: { ref: string }[] = (await api(`git/matching-refs/tags/v${version}`)) ?? [];
    if (refs.some((r) => r.ref === `refs/tags/v${version}`)) refusals.push(`the tag v${version} exists already`);
  }

  for (const [workflow, job] of CHECKS) {
    const said = await conclusion(api, sha, workflow, job);
    if (said !== "success") refusals.push(`${workflow}, "${job}": ${said}`);
  }

  if (!dryRun) {
    const status = (await api(`compare/master...${sha}`))?.status;
    if (status !== "identical" && status !== "behind") refusals.push("the commit is not on master");
    // Publishing the draft creates the tag. A workflow of the tagged commit that builds on v* tags would then
    // put its own files, under the same names, over the release.
    const old = await file(api, ".github/workflows/build-desktop.yml", sha);
    if (old && /^\s*tags:.*\bv\*/m.test(old) && (await api("actions/workflows/build-desktop.yml"))?.state !== "disabled_manually") {
      refusals.push(`build-desktop.yml builds the Electron app on a v* tag and would overwrite the release: disable it first (gh workflow disable build-desktop.yml)`);
    }
  }
  return { version, refusals };
}

function github(repo: string, token: string): Api {
  return async (path) => {
    const answer = await fetch(`https://api.github.com/repos/${repo}/${path}`, {
      headers: { accept: "application/vnd.github+json", authorization: `Bearer ${token}`, "x-github-api-version": "2022-11-28" },
    });
    if (answer.status === 404) return null;
    if (!answer.ok) throw new Error(`GitHub answered ${answer.status} for ${path}`);
    return answer.json();
  };
}

if (import.meta.main) {
  const { SHA = "", DRY_RUN, GITHUB_REPOSITORY, GITHUB_TOKEN, GITHUB_OUTPUT } = process.env;
  if (!GITHUB_REPOSITORY || !GITHUB_TOKEN) throw new Error("GITHUB_REPOSITORY and GITHUB_TOKEN must be set");
  // Only the word "false" publishes anything.
  const { version, refusals } = await gate(github(GITHUB_REPOSITORY, GITHUB_TOKEN), SHA, DRY_RUN !== "false");
  for (const r of refusals) console.log(`::error title=Not released::${r}`);
  if (refusals.length) process.exit(1);
  if (GITHUB_OUTPUT) appendFileSync(GITHUB_OUTPUT, `version=${version}\n`);
  console.log(`${SHA} may be built as release ${version}`);
}
