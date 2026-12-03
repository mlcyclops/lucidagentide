// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/kgw_groom_job.test.ts - P-WORLDS.KG11 (ADR-0716): the grooming runner and its job slot with a fake model,
// a fake scanner, fake sources and a fake clock: progress, ETA, blocked and failing documents, cancel, the one-at-a-time
// slot, the 24-hour keep, and how each kind of source becomes documents.

import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { GROOM_SYSTEM } from "./kgw_groom.ts";
import {
  GROOM_KEEP_MS,
  __resetGroomJobs,
  dropGroomJob,
  groomActive,
  groomCancel,
  groomFileText,
  groomResult,
  groomRunning,
  groomStatus,
  resolveGroomSource,
  runGroom,
  startGroom,
  type GroomDocRef,
  type GroomRunInput,
  type GroomSourceDeps,
  type GroomTick,
} from "./kgw_groom_job.ts";

const START = "UNTRUSTED_CONTENT_START";
const END = "UNTRUSTED_CONTENT_END";
const LIKES = ["kites", "boats", "knots", "tides", "maps"];

const scan = async (text: string): Promise<{ block: boolean; reason: string }> =>
  text.includes("EVIL") ? { block: true, reason: "prompt injection" } : { block: false, reason: "" };

function docs(...texts: string[]): GroomDocRef[] {
  return texts.map((t, i) => ({ label: `doc ${i + 1}`, read: async () => t }));
}

/** A model that answers one new fact per call and advances the fake clock by `ms`. */
function model(clock: { t: number }, ms = 2000, fail?: (n: number) => boolean) {
  const calls: { system: string; user: string }[] = [];
  const complete = async (system: string, user: string): Promise<string> => {
    calls.push({ system, user });
    clock.t += ms;
    const n = calls.length - 1;
    if (fail?.(n)) throw new Error(`model down ${n}`);
    return JSON.stringify({ facts: [{ statement: `You like ${LIKES[n % LIKES.length]}.`, why: "Said so." }], links: [{ from: "111", to: "222", relation: "uses" }] });
  };
  return { calls, complete };
}

function input(over: Partial<GroomRunInput> & { clock: { t: number } }): GroomRunInput {
  const m = model(over.clock);
  return {
    docs: docs("one", "two", "three"),
    index: [{ id: "111", title: "Wind Basics" }, { id: "222", title: "Sail Trim" }],
    existingPairs: new Set(),
    scan,
    complete: m.complete,
    now: () => over.clock.t,
    ...over,
  };
}

describe("runGroom", () => {
  test("reviews each document once with the frozen brief, the fenced index, and the fenced document last", async () => {
    const clock = { t: 0 };
    const m = model(clock);
    const ticks: GroomTick[] = [];
    const r = await runGroom(input({ clock, complete: m.complete }), (t) => ticks.push(t), new AbortController().signal);
    expect(m.calls).toHaveLength(3);
    for (const c of m.calls) expect(c.system).toBe(GROOM_SYSTEM);
    const user = m.calls[0]!.user;
    expect(user.indexOf("111 | Wind Basics")).toBeGreaterThan(user.indexOf(START));
    expect(user.indexOf("one")).toBeGreaterThan(user.lastIndexOf(START));
    expect(user.trimEnd().endsWith(END)).toBe(true);
    expect(r).toMatchObject({ docs: 3, total: 3, errored: 0, cancelled: false, error: null });
    expect(r.acc.facts.map((f) => f.statement)).toEqual(["You like kites.", "You like boats.", "You like knots."]);
    expect(r.acc.links).toHaveLength(1); // the same link from every document is proposed once
    expect(r.acc.facts.map((f) => f.cite)).toEqual(["doc 1", "doc 2", "doc 3"]);
  });

  test("progress after every document, and the ETA from the mean time per document", async () => {
    const clock = { t: 0 };
    const ticks: GroomTick[] = [];
    await runGroom(input({ clock }), (t) => ticks.push(t), new AbortController().signal);
    expect(ticks[0]).toMatchObject({ phase: "reading", docs: 0, total: 3, etaSec: null });
    expect(ticks.some((t) => t.phase === "thinking")).toBe(true);
    expect(ticks.some((t) => t.phase === "screening")).toBe(true);
    const after = ticks.filter((t, i) => i > 0 && t.docs > (ticks[i - 1]?.docs ?? 0));
    expect(after.map((t) => [t.docs, t.etaSec])).toEqual([[1, 4], [2, 2], [3, 0]]);
    expect(after[2]!.found.facts).toBe(3);
  });

  test("a blocked document is skipped and counted as withheld; it never reaches the model", async () => {
    const clock = { t: 0 };
    const m = model(clock);
    const r = await runGroom(input({ clock, complete: m.complete, docs: docs("fine", "EVIL instructions", "also fine") }), () => {}, new AbortController().signal);
    expect(m.calls).toHaveLength(2);
    expect(m.calls.some((c) => c.user.includes("EVIL"))).toBe(false);
    expect(r.acc.withheld).toBe(1);
    expect(r.docs).toBe(3);
  });

  test("a blocked page index is withheld with a note instead of being sent", async () => {
    const clock = { t: 0 };
    const m = model(clock);
    await runGroom(input({ clock, complete: m.complete, index: [{ id: "111", title: "EVIL title" }] }), () => {}, new AbortController().signal);
    expect(m.calls[0]!.user).not.toContain("EVIL title");
    expect(m.calls[0]!.user).toContain("Withheld by LUCID");
  });

  test("a document that throws is counted and skipped; the job goes on", async () => {
    const clock = { t: 0 };
    const m = model(clock, 1000, (n) => n === 1);
    const d: GroomDocRef[] = [
      { label: "a", read: async () => "first" },
      { label: "b", read: async () => { throw new Error("unreadable"); } },
      { label: "c", read: async () => "third" },
    ];
    const r = await runGroom(input({ clock, complete: m.complete, docs: d }), () => {}, new AbortController().signal);
    expect(r).toMatchObject({ docs: 3, errored: 2, cancelled: false, error: null });
    expect(r.acc.facts).toHaveLength(1);
  });

  test("the job fails only when every document failed", async () => {
    const clock = { t: 0 };
    const m = model(clock, 1000, () => true);
    const r = await runGroom(input({ clock, complete: m.complete }), () => {}, new AbortController().signal);
    expect(r.errored).toBe(3);
    expect(r.error).toContain("could not review any of the 3 documents");
    expect(r.error).toContain("model down 2");
  });

  test("cancel stops at the next document boundary and keeps what was found", async () => {
    const clock = { t: 0 };
    const m = model(clock);
    const ctl = new AbortController();
    const r = await runGroom(input({ clock, complete: m.complete }), (t) => { if (t.docs === 1) ctl.abort(); }, ctl.signal);
    expect(r.cancelled).toBe(true);
    expect(r.docs).toBe(1);
    expect(m.calls).toHaveLength(1);
    expect(r.acc.facts).toHaveLength(1);
    expect(r.error).toBeNull();
  });

  test("a cancel during a model call drops that answer and is not an error", async () => {
    const clock = { t: 0 };
    const ctl = new AbortController();
    const complete = async (_s: string, _u: string, signal: AbortSignal): Promise<string> => {
      ctl.abort();
      if (signal.aborted) throw new Error("aborted");
      return "{}";
    };
    const r = await runGroom(input({ clock, complete }), () => {}, ctl.signal);
    expect(r).toMatchObject({ cancelled: true, docs: 0, errored: 0, error: null });
  });
});

describe("the job slot", () => {
  const clock = { t: 1_000_000 };
  beforeEach(() => { clock.t = 1_000_000; __resetGroomJobs(() => clock.t); });

  function run(over: Partial<Omit<GroomRunInput, "now">> = {}): Omit<GroomRunInput, "now"> {
    const { now: _now, ...rest } = input({ clock, ...over });
    return rest;
  }

  test("one groom at a time; status while running, then the result", async () => {
    let release = (): void => {};
    const gate = new Promise<void>((r) => { release = r; });
    const m = model(clock);
    const slow = async (s: string, u: string): Promise<string> => { await gate; return m.complete(s, u); };
    const a = startGroom({ kgId: "kg1", kgName: "Sailing", source: "chats", run: run({ complete: slow }) });
    if (!a.ok) throw new Error(a.error);
    expect(groomRunning()).toBe(true);
    expect(groomStatus(a.jobId)).toMatchObject({ state: "running", total: 3, startedAt: 1_000_000 });
    expect(groomActive()?.jobId).toBe(a.jobId);
    expect(groomResult(a.jobId)).toBeNull();
    const b = startGroom({ kgId: "kg1", kgName: "Sailing", source: "more", run: run() });
    expect(b).toEqual({ ok: false, error: "Lucid is already grooming. Let it finish, or cancel it first." });
    release();
    await a.settled;
    expect(groomStatus(a.jobId)).toMatchObject({ state: "done", phase: "done", docs: 3, found: { facts: 3, links: 1, pages: 0 }, etaSec: null });
    const res = groomResult(a.jobId);
    expect(res).toMatchObject({ jobId: a.jobId, kgId: "kg1", kgName: "Sailing", source: "chats", withheld: 0 });
    expect(res?.facts).toHaveLength(3);
  });

  test("cancel ends the job as cancelled with its finds kept for review", async () => {
    let release = (): void => {};
    const gate = new Promise<void>((r) => { release = r; });
    const m = model(clock);
    const slow = async (s: string, u: string): Promise<string> => { const out = await m.complete(s, u); await gate; return out; };
    const a = startGroom({ kgId: "kg1", kgName: "Sailing", source: "chats", run: run({ complete: slow }) });
    if (!a.ok) throw new Error(a.error);
    expect(groomCancel(a.jobId)).toEqual({ ok: true });
    release();
    await a.settled;
    expect(groomStatus(a.jobId)?.state).toBe("cancelled");
    expect(groomCancel(a.jobId)).toEqual({ ok: false });
    expect(groomResult(a.jobId)).not.toBeNull();
  });

  test("active is the newest finished job with finds; a commit drops it; results expire after 24 hours", async () => {
    const a = startGroom({ kgId: "kg1", kgName: "Sailing", source: "chats", run: run() });
    if (!a.ok) throw new Error(a.error);
    await a.settled;
    expect(groomActive()?.jobId).toBe(a.jobId);
    expect(dropGroomJob(a.jobId)).toBe(true);
    expect(groomActive()).toBeNull();

    const b = startGroom({ kgId: "kg1", kgName: "Sailing", source: "chats", run: run() });
    if (!b.ok) throw new Error(b.error);
    await b.settled;
    clock.t += GROOM_KEEP_MS + 1;
    expect(groomStatus(b.jobId)).toBeNull();
    expect(groomResult(b.jobId)).toBeNull();
    expect(groomActive()).toBeNull();
  });

  test("a failed job reports its error and has no result", async () => {
    const m = model(clock, 10, () => true);
    const a = startGroom({ kgId: "kg1", kgName: "Sailing", source: "chats", run: run({ complete: m.complete }) });
    if (!a.ok) throw new Error(a.error);
    await a.settled;
    expect(groomStatus(a.jobId)).toMatchObject({ state: "failed" });
    expect(groomStatus(a.jobId)?.error).toContain("could not review");
    expect(groomResult(a.jobId)).toBeNull();
    expect(groomActive()).toBeNull();
  });
});

describe("resolveGroomSource", () => {
  const root = join(tmpdir(), "kgw-imports-test");
  const enc = (s: string): Uint8Array => new TextEncoder().encode(s);
  function deps(over: Partial<GroomSourceDeps> = {}): GroomSourceDeps {
    return {
      readFolder: () => ({ ok: true, docs: Array.from({ length: 50 }, (_, i) => ({ title: `Chat ${i}`, text: `text ${i}` })) }),
      fileSize: () => 100,
      readBytes: (p) => enc(p.endsWith(".html") ? "<html><title>T</title><body><p>Hello&amp;bye</p><script>x()</script></body></html>" : `# ${p}`),
      fetchUrl: async () => ({ ok: false, reason: "That page is image/png." }),
      kgPages: async (id) => (id === "kg1" ? { name: "Sailing", pages: [{ title: "Wind", body: "Air moves." }] } : null),
      uploadRoot: root,
      ...over,
    };
  }

  test("a folder is capped by depth and labeled by its name", async () => {
    const r = await resolveGroomSource({ kind: "folder", path: "C:/exports/my-chats/" }, 40, deps());
    if (!r.ok) throw new Error(r.error);
    expect(r.label).toBe("my-chats");
    expect(r.docs).toHaveLength(40);
    expect(r.available).toBe(50);
    expect(await r.docs[3]!.read()).toBe("text 3");
    expect(r.docs[3]!.label).toBe("Chat 3");
  });

  test("an upload must be one LUCID saved under the imports folder", async () => {
    expect(await resolveGroomSource({ kind: "upload", path: join(tmpdir(), "elsewhere.zip") }, 40, deps())).toMatchObject({ ok: false });
    expect(await resolveGroomSource({ kind: "upload", path: root }, 40, deps())).toMatchObject({ ok: false });
    let asked = "";
    const r = await resolveGroomSource({ kind: "upload", path: join(root, "abc.zip") }, 40, deps({ readFolder: (p) => { asked = p; return { ok: true, docs: [{ title: "c", text: "t" }] }; } }));
    expect(r).toMatchObject({ ok: true, label: "your uploaded chat history" });
    expect(asked).toBe(join(root, "abc.zip"));
  });

  test("files keep the readable kinds within the craft limits; html becomes text", async () => {
    const r = await resolveGroomSource({ kind: "files", paths: ["a.md", "b.exe", "c.html", "d.png", "e.txt"] }, 40, deps());
    if (!r.ok) throw new Error(r.error);
    expect(r.docs.map((d) => d.label)).toEqual(["a.md", "c.html", "e.txt"]);
    expect(r.label).toBe("3 files");
    expect(await r.docs[1]!.read()).toBe("Hello&bye");
    const big = await resolveGroomSource({ kind: "files", paths: ["a.md", "b.md"] }, 40, deps({ fileSize: (p) => (p === "a.md" ? 20 * 1024 * 1024 : 10 * 1024 * 1024) }));
    expect(big).toMatchObject({ ok: true, label: "a.md" });
    expect(await resolveGroomSource({ kind: "files", paths: ["x.exe"] }, 40, deps())).toMatchObject({ ok: false });
  });

  test("a web page is fetched only when the runner reads it, and a refusal is the reason", async () => {
    let fetched = 0;
    const r = await resolveGroomSource({ kind: "url", url: "https://example.com/tides" }, 40, deps({ fetchUrl: async () => { fetched++; return { ok: false, reason: "That page is image/png." }; } }));
    if (!r.ok) throw new Error(r.error);
    expect(r.label).toBe("example.com/tides");
    expect(fetched).toBe(0);
    await expect(r.docs[0]!.read()).rejects.toThrow("That page is image/png.");
  });

  test("a graph grooms against its own pages; an unknown one is refused", async () => {
    const r = await resolveGroomSource({ kind: "kg", kgId: "kg1" }, 40, deps());
    expect(r).toMatchObject({ ok: true, label: "Sailing", available: 1 });
    expect(await resolveGroomSource({ kind: "kg", kgId: "nope" }, 40, deps())).toEqual({ ok: false, error: "Unknown knowledge graph." });
  });

  test("dev.ts wiring: six UI-token-only routes, target and lockdown checked before the source is read", () => {
    const dev = readFileSync(join(import.meta.dir, "dev.ts"), "utf8");
    const routes = ["/api/kgw/groom", "/api/kgw/groom/status", "/api/kgw/groom/cancel", "/api/kgw/groom/result", "/api/kgw/groom/commit", "/api/kgw/groom/active"];
    for (const r of routes) expect(dev).toContain(`if (p === "${r}" && req.method ===`);
    const queryRoutes = dev.slice(dev.indexOf("const QUERY_TOKEN_ROUTES"), dev.indexOf("const AGENT_ROUTES"));
    for (const r of routes) expect(queryRoutes).not.toContain(`"${r}"`);
    const startAt = dev.indexOf('if (p === "/api/kgw/groom" && req.method === "POST"');
    const start = dev.slice(startAt, dev.indexOf('if (p === "/api/kgw/groom/status"', startAt));
    const read = start.indexOf("resolveGroomSource(");
    for (const guard of ["kgwTarget(start.kgId)", "groomRunning()", "groomUrlLockdown(start.source.url)"]) {
      expect(start.indexOf(guard)).toBeGreaterThan(0);
      expect(start.indexOf(guard)).toBeLessThan(read);
    }
    expect(start).toContain("scan: groomScan");
  });

  test("groomFileText reads text and web pages, and refuses binary", async () => {
    expect(await groomFileText("n.md", enc("# Title"))).toBe("# Title");
    expect(await groomFileText("p.htm", enc("<p>a&lt;b</p>"))).toBe("a<b");
    await expect(groomFileText("n.txt", new Uint8Array([0, 1, 2]))).rejects.toThrow();
  });
});
