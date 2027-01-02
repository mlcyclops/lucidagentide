// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { CHECKS, gate, type Api } from "./release_gate.ts";

const SHA = "a".repeat(40);
const content = (text: string) => ({ content: Buffer.from(text).toString("base64") });

/** A repository where the commit may be released: 2.9.0 over 2.8.4, every check green, on master. */
function answers(): Record<string, any> {
  const runs = (id: number) => ({ workflow_runs: [{ id: 9, event: "pull_request" }, { id, event: "workflow_dispatch" }] });
  const passed = (...names: string[]) => ({ jobs: names.map((name) => ({ name, conclusion: "success" })) });
  return {
    [`contents/desktop/version.ts?ref=${SHA}`]: content(`export const APP_VERSION = "2.9.0";\n`),
    [`contents/desktop/package.json?ref=${SHA}`]: content(`{"version":"2.9.0"}`),
    [`contents/.github/workflows/build-desktop.yml?ref=${SHA}`]: content(`on:\n  push:\n    tags: ["v*"]\n`),
    "releases?per_page=100&page=1": [
      { tag_name: "latest", draft: false, prerelease: false },
      { tag_name: "v2.8.4", draft: false, prerelease: false },
      { tag_name: "v3.0.0-beta.1", draft: false, prerelease: true },
      { tag_name: "v2.10.0", draft: true, prerelease: false },
    ],
    "git/matching-refs/tags/v2.9.0": [{ ref: "refs/tags/v2.9.0-beta.1" }],
    [`actions/workflows/rust-app.yml/runs?head_sha=${SHA}&per_page=100`]: runs(1),
    [`actions/workflows/engine-tests.yml/runs?head_sha=${SHA}&per_page=100`]: runs(2),
    "actions/runs/1/jobs?per_page=100": passed(...CHECKS.slice(0, 3).map(([, job]) => job)),
    "actions/runs/2/jobs?per_page=100": passed(CHECKS[3]![1]),
    [`compare/master...${SHA}`]: { status: "behind" },
    "actions/workflows/build-desktop.yml": { state: "disabled_manually" },
  };
}

function api(change: Record<string, any> = {}): Api {
  const all = { ...answers(), ...change };
  return async (path) => {
    if (!(path in all)) throw new Error(`the gate asked for ${path}`);
    return all[path];
  };
}

const refused = async (change: Record<string, any>, dryRun = false) => (await gate(api(change), SHA, dryRun)).refusals.join("\n");

describe("release gate", () => {
  test("lets a higher version with green checks through", async () => {
    expect(await gate(api(), SHA, false)).toEqual({ version: "2.9.0", refusals: [] });
  });

  test("takes nothing but a full commit id", async () => {
    expect((await gate(api(), "master", true)).refusals).toEqual([`"master" is not a full commit id`]);
  });

  test("refuses a version that is not higher than the released one", async () => {
    const releases = [{ tag_name: "v2.9.0", draft: false, prerelease: false }];
    expect(await refused({ "releases?per_page=100&page=1": releases })).toContain("not higher than the released 2.9.0");
  });

  test("compares versions as numbers", async () => {
    const releases = [{ tag_name: "v2.10.0", draft: false, prerelease: false }];
    expect(await refused({ "releases?per_page=100&page=1": releases })).toContain("not higher than the released 2.10.0");
  });

  test("refuses when there is no released version to compare with", async () => {
    expect(await refused({ "releases?per_page=100&page=1": [] })).toContain("no released version");
  });

  test("refuses a tag that exists and a manifest that names another version", async () => {
    const said = await refused({
      "git/matching-refs/tags/v2.9.0": [{ ref: "refs/tags/v2.9.0" }],
      [`contents/desktop/package.json?ref=${SHA}`]: content(`{"version":"2.8.4"}`),
    });
    expect(said).toContain("the tag v2.9.0 exists already");
    expect(said).toContain("desktop/package.json does not name 2.9.0");
  });

  test("refuses a red, an unfinished and a missing check", async () => {
    const jobs = { jobs: [{ name: CHECKS[0]![1], conclusion: "failure" }, { name: CHECKS[1]![1], conclusion: null }] };
    const said = await refused({ "actions/runs/1/jobs?per_page=100": jobs });
    expect(said).toContain(`"${CHECKS[0]![1]}": failure`);
    expect(said).toContain(`"${CHECKS[1]![1]}": not finished`);
    expect(said).toContain(`"${CHECKS[2]![1]}": no full run`);
  });

  test("does not count the run of a pull request, which tests only what it changes", async () => {
    const only = { workflow_runs: [{ id: 1, event: "pull_request" }] };
    expect(await refused({ [`actions/workflows/engine-tests.yml/runs?head_sha=${SHA}&per_page=100`]: only })).toContain("no full run");
  });

  test("makes no draft of a commit off master, or while the tag build of the Electron app is on", async () => {
    const change = { [`compare/master...${SHA}`]: { status: "ahead" }, "actions/workflows/build-desktop.yml": { state: "active" } };
    const said = await refused(change);
    expect(said).toContain("not on master");
    expect(said).toContain("would overwrite the release");
    expect(await refused(change, true)).toBe("");
  });

  test("does not ask for the tag build to be off when the commit has none", async () => {
    const gone = { [`contents/.github/workflows/build-desktop.yml?ref=${SHA}`]: null, "actions/workflows/build-desktop.yml": { state: "active" } };
    expect(await refused(gone)).toBe("");
  });

  test("an answer it cannot get is an error, not a yes", async () => {
    const down: Api = async () => { throw new Error("GitHub answered 500"); };
    await expect(gate(down, SHA, true)).rejects.toThrow("500");
  });
});
