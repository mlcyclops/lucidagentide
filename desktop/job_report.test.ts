// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_report.test.ts - P-SCHED.REPORT1 (ADR-0860): what the report says is what happened, and nothing the
// agent wrote can act on the page.

import { afterEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { newReportIn, openCommand, parseReport, renderReport, reportInstructions, saveReport, type ReportRun } from "./job_report.ts";

const run = (over: Partial<ReportRun> = {}): ReportRun => ({ agent: "FixIt", jobName: "FixIt: daily", prompt: "check the repos", folder: "C:\\work", startedAt: 1_800_000_000_000, endedAt: 1_800_000_720_000, outcome: "ok", ...over });
const block = (o: unknown): string => `Here you go.\n\n\`\`\`lucid-report\n${JSON.stringify(o, null, 2)}\n\`\`\`\n`;

describe("reading the agent's block", () => {
  test("the shape the agent is shown parses as a report", () => {
    const { report } = parseReport(reportInstructions());
    expect(report?.headline).toBe("The verdict in one sentence");
    expect(report?.diagrams).toHaveLength(1);
  });
  test("the last block wins, the words around it stay, and a fence inside a string does not end it", () => {
    const { report, rest } = parseReport(`${block({ headline: "draft" })}${block({ headline: "final", done: [{ title: "ran", detail: "```js\nx\n```" }] })}Bye.`);
    expect(report?.headline).toBe("final");
    expect(report?.done[0]!.detail).toContain("```js");
    expect(rest).toEndWith("Bye.");
  });
  test("cut off, not JSON, empty, or the wrong types: no report, never a throw", () => {
    for (const a of ["```lucid-report\n{\"headline\": \"x", "```lucid-report\nnope\n```", block({}), block([1]), block({ headline: 5, done: "x", tables: [{ columns: [], rows: 1 }] }).replace("5", "null")]) {
      expect(parseReport(a).report).toBeNull();
    }
  });
});

describe("the page", () => {
  test("a diagram too large to draw gives way to a line of text", () => {
    const nodes = Array.from({ length: 200 }, (_, i) => `row ${i}`);
    const edges = Array.from({ length: 400 }, (_, i) => [`row ${i % 200}`, `row ${(i * 7 + 1) % 200}`]);
    const small = { heading: "Small", spec: { nodes: ["a", "b"], edges: [["a", "b"]] } };
    const { html } = renderReport(run(), block({ headline: "h", diagrams: [{ heading: "Large", spec: { nodes, edges } }, small] }));
    expect(html).toContain("This diagram is too large to draw here (more than 40 boxes or 80 links).");
    expect(html.match(/<svg[^>]*class="sketch/g)?.length ?? html.split('<div class="draw">').length - 1).toBe(1);
  }, 60_000);
  test("agent text is inert: no markup, no script URL, no secret", () => {
    const evil = `"><img src=x onerror=alert(1)><script>alert(2)</script>`;
    const { html } = renderReport(run({ agent: evil, jobName: evil, prompt: evil, folder: evil }), block({
      headline: evil, summary: evil, stats: [{ label: evil, value: evil, note: evil }], next: [evil],
      attention: [{ title: evil, detail: evil, severity: evil, action: evil, links: [{ label: evil, url: "javascript:alert(1)" }, { label: "ok", url: "https://example.com/a?b=\"c" }] }],
      tables: [{ title: evil, columns: [evil], rows: [[evil]] }], charts: [{ title: evil, unit: evil, data: [{ label: evil, value: 1 }] }],
      diagrams: [{ heading: evil, spec: { nodes: [{ id: "a", title: evil }], edges: [] } }],
      done: [{ title: "key ghp_abcdefghijklmnopqrstuvwxyz0123456789" }],
    }));
    expect(html).not.toContain("<img");
    expect(html.match(/<script/g)).toHaveLength(1); // the page's own theme script
    expect(html).not.toContain("javascript:");
    expect(html).toContain('href="https://example.com/a?b=%22c"');
    expect(html).not.toContain("ghp_abc");
    expect(html).toContain("default-src 'none'");
  });
  test("a failed run leads with the failure, whatever the agent claimed", () => {
    const { html } = renderReport(run({ outcome: "timeout", error: "canceled after 60 min" }), block({ headline: "Everything is great" }));
    expect(html).toContain("1 item waiting on you");
    expect(html).toContain("Stopped at its time limit");
    expect(html).toContain("canceled after 60 min");
  });
  test("without a block the agent's own words are shown and labeled, and nothing claims all is clear on its behalf", () => {
    const { html, headline } = renderReport(run(), "I checked **two** repos.");
    expect(headline).toBe("FixIt finished its run.");
    expect(html).toContain("did not send a structured report");
    expect(html).toContain("I checked <b>two</b> repos.");
    expect(html).not.toContain("Nothing is waiting on you.");
  });
  test("odd numbers draw: one point, all negative, zeros left out", () => {
    const { html } = renderReport(run(), block({ headline: "n", charts: [
      { title: "one", type: "line", data: [{ label: "a", value: 3 }] }, { title: "down", type: "line", data: [{ label: "a", value: -3 }, { label: "b", value: -1 }] },
      { title: "zero", type: "bar", data: [{ label: "a", value: 0 }] }, { title: "bad", type: "donut", data: [{ label: "a", value: "x" }, { label: "b", value: -2 }] },
    ] }));
    expect(html).not.toMatch(/NaN|Infinity/);
    expect(html).toContain(">one<");
    expect(html).toContain(">down<");
    expect(html).not.toContain(">zero<");
    expect(html).not.toContain(">bad<");
  });
});

describe("files", () => {
  const dirs: string[] = [];
  const prior = process.env.LUCID_DATA_ROOT;
  const tmp = (): string => { const d = mkdtempSync(join(tmpdir(), "lucid-report-")); dirs.push(d); return d; };
  afterEach(() => {
    if (prior === undefined) delete process.env.LUCID_DATA_ROOT; else process.env.LUCID_DATA_ROOT = prior;
    for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
  });
  test("a report lands under the data root whatever the agent is called, and two jobs in one second do not collide", () => {
    const root = tmp();
    process.env.LUCID_DATA_ROOT = root;
    const a = saveReport("../../evil", "job_a", 1_800_000_000_000, "one"), b = saveReport("../../evil", "job_b", 1_800_000_000_000, "two");
    expect(a.startsWith(join(root, "job-reports", "evil"))).toBe(true);
    expect(readFileSync(a, "utf8")).toBe("one");
    expect(readFileSync(b, "utf8")).toBe("two");
  });
  test("the run's own report: the newest HTML file written since it started; none is null", () => {
    const folder = tmp();
    expect(newReportIn(folder, 0)).toBeNull();
    mkdirSync(join(folder, "reports"));
    for (const [name, at] of [["old.html", 100], ["new.html", 300], ["mid.html", 200], ["data.json", 400]] as const) {
      writeFileSync(join(folder, "reports", name), "x");
      utimesSync(join(folder, "reports", name), at, at);
    }
    expect(newReportIn(folder, 150_000)).toBe(join(folder, "reports", "new.html"));
    expect(newReportIn(folder, 350_000)).toBeNull();
  });
  test("the file is one argument of a program named by its full path", () => {
    expect(openCommand("C:\\a b\\r&x.html", "win32", { SystemRoot: "C:\\Windows" })).toEqual(["C:\\Windows\\explorer.exe", "C:\\a b\\r&x.html"]);
    expect(openCommand("/r.html", "darwin")).toEqual(["/usr/bin/open", "/r.html"]);
    expect(openCommand("/r.html", "linux")).toEqual(["/usr/bin/xdg-open", "/r.html"]);
  });
});
