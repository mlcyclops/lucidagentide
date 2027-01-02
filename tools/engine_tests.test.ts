// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { again, FEW, IGNORES, parseJunit, reasonFor, testFiles, type Case, type LeftOut } from "./engine_tests.ts";

const REPO = join(import.meta.dir, "..");

const REPORT = `<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="bun test" tests="4" failures="1" skipped="1" time="2.5">
  <testsuite name="desktop/a.test.ts" file="desktop/a.test.ts" tests="3" assertions="2" failures="1" skipped="1" time="2.25" hostname="h">
    <testsuite name="the copy&apos;s &lt;name&gt;" file="desktop/a.test.ts" line="3" tests="2" assertions="2" failures="1" skipped="0" time="0.1" hostname="h">
      <testcase name="lands &amp; stays" classname="the copy&apos;s &lt;name&gt;" time="0.01" file="desktop/a.test.ts" line="4" assertions="1" />
      <testcase name="says &quot;no&quot;" classname="the copy&apos;s &lt;name&gt;" time="0.02" file="desktop/a.test.ts" line="8" assertions="1">
        <failure type="AssertionError" message="a &lt;skipped /&gt; in the text is no skip">AssertionError</failure>
      </testcase>
    </testsuite>
    <testcase name="only on Windows" classname="" time="0" file="desktop/a.test.ts" line="20" assertions="0">
      <skipped />
    </testcase>
  </testsuite>
  <testsuite name="harness/b.test.ts" file="harness/b.test.ts" tests="1" assertions="1" failures="0" skipped="0" time="0.25" hostname="h">
    <testcase name="one" classname="" time="0.2" file="harness/b.test.ts" line="2" assertions="1" />
  </testsuite>
</testsuites>`;

test("a junit report gives the seconds of each file, not of its describe blocks, and how every test ended", () => {
  const { seconds, cases } = parseJunit(REPORT);
  expect([...seconds]).toEqual([["desktop/a.test.ts", 2.25], ["harness/b.test.ts", 0.25]]);
  expect(cases).toEqual([
    { file: "desktop/a.test.ts", name: "the copy's <name> > lands & stays", state: "passed" },
    { file: "desktop/a.test.ts", name: "the copy's <name> > says \"no\"", state: "failed" },
    { file: "desktop/a.test.ts", name: "only on Windows", state: "skipped" },
    { file: "harness/b.test.ts", name: "one", state: "passed" },
  ]);
});

test("only a wait that ran out is marked for a second run, not a failed expectation, a crash or a passed test", () => {
  const ends = (name: string, failure: string) => `<testcase name="${name}" classname="" time="1" file="a.test.ts" line="1">${failure}</testcase>`;
  const xml = [
    ends("bun's limit", '<failure type="TimeoutError" message="test timed out" />'),
    ends("a wait", '<failure type="Error" message="timed out waiting for the server">Error</failure>'),
    ends("compared", '<failure type="AssertionError" message="expect(received).toBe(expected)&#10;Expected: &quot;timed out&quot;">x</failure>'),
    ends("crashed", '<failure type="TypeError" message="null is not an object, timeout">x</failure>'),
    ends("threw", '<failure type="Error" message="no such file">x</failure>'),
    ends("passed", ""),
  ].join("\n");
  expect(parseJunit(xml).cases.filter((c) => c.wait).map((c) => c.name)).toEqual(["bun's limit", "a wait"]);
});

test("a failed test that passes alone is unsteady; one that fails twice, looks for a race or is one of many stays red", async () => {
  const fail = (file: string, name: string): Case => ({ file, name, state: "failed", wait: true });
  const ran: string[] = [];
  const run = (second: Case[], problems: string[] = []) => async (file: string) => {
    ran.push(file);
    return { cases: second.filter((c) => c.file === file), problems, log: "" };
  };
  const busy = fail("a.test.ts", "waits"), broken: Case = { file: "a.test.ts", name: "is wrong", state: "failed" }, race = fail("a.test.ts", "two writers race"), traced = fail("trace.test.ts", "a trace");
  const second: Case[] = [{ ...busy, state: "passed" }, broken, { ...race, state: "passed" }, { ...traced, state: "passed" }];
  expect(await again([busy, broken, race, traced], run(second))).toEqual({ still: [broken, race], unsteady: [busy, traced] });
  // A second run that did not go through, or that no longer has the test, proves nothing.
  expect((await again([busy], run([{ ...busy, state: "passed" }], ["ended by SIGKILL"]))).still).toEqual([busy]);
  expect((await again([busy], run([]))).still).toEqual([busy]);
  ran.length = 0;
  const many = Array.from({ length: FEW + 1 }, (_, i) => fail(`${i}.test.ts`, "waits"));
  expect((await again(many, run([]))).still).toEqual(many);
  expect(ran).toEqual([]);
});

test("a skip is accepted only by an entry for its file, and its test when the entry names one", () => {
  const rules: LeftOut[] = [{ file: "desktop/a.test.ts", match: "on Windows", reason: "Windows only" }, { file: "harness/b.test.ts", match: ["needs the assets", "real speech"], reason: "assets" }];
  const skip = (file: string, name: string) => reasonFor({ file, name, state: "skipped" }, rules);
  expect(skip("desktop/a.test.ts", "only on Windows")).toBe("Windows only");
  expect(skip("desktop/a.test.ts", "a new test somebody switched off")).toBeNull();
  expect(skip("desktop/other.test.ts", "only on Windows")).toBeNull();
  expect(skip("harness/b.test.ts", "real speech: the fixture")).toBe("assets");
  // An entry covers the tests it names, never the rest of its file.
  expect(skip("harness/b.test.ts", "a test that needs nothing and was skipped by mistake")).toBeNull();
  expect(reasonFor({ file: "harness/b.test.ts", name: "anything", state: "skipped" }, [{ file: "harness/b.test.ts", match: "", reason: "x" }, { file: "harness/b.test.ts", match: [], reason: "x" }])).toBeNull();
});

test("the gate leaves out the trees the Makefile leaves out, and nothing else", () => {
  const line = /^TEST_IGNORES := (.*)$/m.exec(readFileSync(join(REPO, "Makefile"), "utf8"))![1]!;
  expect([...line.matchAll(/--path-ignore-patterns='([^']+)'/g)].map((m) => m[1]!)).toEqual(IGNORES);
  const files = testFiles();
  expect(files).toContain("tools/engine_tests.test.ts");
  expect(files).toContain("desktop/write_claims.test.ts");
  expect(files.filter((f) => /^(vendor|desktop\/release|lucidaddon_audit)\//.test(f) || f.includes("node_modules/"))).toEqual([]);
});

test("every entry of the left-out list names a test file that exists, the tests it covers, and a reason", () => {
  const rules = JSON.parse(readFileSync(join(import.meta.dir, "engine_tests_left_out.json"), "utf8")) as LeftOut[];
  expect(rules.length).toBeGreaterThan(0);
  for (const r of rules) {
    expect({ ...r, exists: existsSync(join(REPO, r.file)), reasoned: r.reason.trim().length > 10 }).toMatchObject({ exists: true, reasoned: true });
    // No entry for a whole file: each names its tests by a part of their name.
    const matches = r.match === undefined ? [] : [r.match].flat();
    expect({ file: r.file, named: matches.length > 0 && matches.every((m) => typeof m === "string" && m.trim().length >= 5) }).toEqual({ file: r.file, named: true });
  }
});
