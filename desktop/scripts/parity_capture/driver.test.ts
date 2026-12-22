// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, readlinkSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { hostname, tmpdir } from "node:os";
import { join } from "node:path";
// @ts-ignore .mjs without types
import { pointIn, runEntry, runStep, runSteps } from "./driver.mjs";
// @ts-ignore .mjs without types
import { SCROLLER, SCROLL_PLAN, createElectronBackend, engineHref, pollTarget, resolveTarget, revealTarget } from "./electron_backend.mjs";
// @ts-ignore .mjs without types
import { assertMemory, assertPortFree, clearStaleProfileLock, engineState, killStarted, pidAlive, portHolder, signalStarted, track, untrack } from "./lifecycle.mjs";
// @ts-ignore .mjs without types
import { createNativeBackend } from "./native_backend.mjs";
// @ts-ignore .ts helper next to the tests
import { testNeeding } from "./test_needs.ts";

let dir: string;
beforeAll(() => { dir = mkdtempSync(join(tmpdir(), "parity-driver-")); });
afterAll(() => rmSync(dir, { recursive: true, force: true }));
const VIDEO = process.env.LUCID_PARITY_VIDEO_TESTS === "1"; // no video is encoded by a test unless this is set
const STILL = ["ffmpeg", "ffprobe", "fc-match"]; // a still is drawn by ffmpeg, measured by ffprobe and captioned in a font fc-match finds
const stillTest = (name: string, fn: () => void | Promise<unknown>, timeout?: number) => testNeeding(STILL, name, fn, timeout);

const ff = (args: string[]) => {
  const r = Bun.spawnSync(["ffmpeg", "-y", "-v", "error", ...args]);
  if (r.exitCode !== 0) throw new Error(r.stderr.toString());
};

type Opts = { rects?: Record<string, any>; frameStepped?: boolean; reportFrames?: number; clipFrames?: number };

function fake(opts: Opts = {}) {
  const calls: string[] = [];
  const rects = opts.rects ?? {};
  const clipFrames = opts.clipFrames ?? 60;
  const stage = {
    async navigate(to: string) { calls.push(`navigate:${to}`); },
    async click(t: any) { calls.push(`click:${t.name}`); },
    async hover(t: any) { calls.push(`hover:${t.name}`); },
    async type(t: any, text: string) { calls.push(`type:${t.name}:${text}`); },
    async key(k: string) { calls.push(`key:${k}`); },
    async drag(t: any, at: any, to: any, seconds: number, button: string) { calls.push(`drag:${t.name}:${button}`); },
    async wheel(t: any, o: any) { calls.push(`wheel:${t.name}:${o.dy}:${o.dx}`); },
    async upload(t: any, files: string[]) { calls.push(`upload:${t.name}:${files.join(",")}`); },
    async drop(t: any, file: string) { calls.push(`drop:${t.name}:${file}`); },
    async paste(t: any, data: any) { calls.push(`paste:${t.name}:${data.file ?? data.text}`); },
    async resize(w: number, h: number) { calls.push(`resize:${w}x${h}`); },
    async waitFor(t: any, s: string) { calls.push(`waitFor:${t.name}:${s}`); },
    async settle(s: number) { calls.push(`settle:${s}`); },
    async rect(t: any) { calls.push(`rect:${t.name}`); return t.name in rects ? rects[t.name] : { x: 100, y: 80, w: 200, h: 100 }; },
    async still(out: string) {
      calls.push("still");
      ff(["-f", "lavfi", "-i", "testsrc=s=640x360:r=1:d=1", "-frames:v", "1", out]);
    },
  };
  const backend = {
    name: "fake",
    frameStepped: opts.frameStepped ?? true,
    async open() {},
    async reset() { calls.push("reset"); },
    async runSetup(steps: any[]) { calls.push("runSetup:" + steps.map((s) => s.do + ":" + (s.target?.name ?? s.seconds ?? "")).join(",")); },
    async walk(_o: unknown, script: (s: unknown) => Promise<void>) {
      calls.push("walk:start");
      await script(stage);
      calls.push("walk:end");
    },
    async record(out: string, o: any, script: (s: any) => Promise<void>) {
      calls.push("record:start");
      await script(stage);
      calls.push("record:end");
      ff(["-f", "lavfi", "-i", `testsrc=s=640x360:r=30:d=${clipFrames / 30}`, "-frames:v", String(clipFrames), "-c:v", "libx264", "-pix_fmt", "yuv420p", out]);
      return { frames: opts.reportFrames ?? clipFrames, fps: 30, seconds: clipFrames / 30, frameStepped: backend.frameStepped };
    },
    async close() {},
  };
  return { backend, stage, calls };
}

const T = (name: string) => ({ role: "button", name });
const entry = (over: any = {}) => ({
  id: "UNIT-ONE",
  rows: ["UNIT-001"],
  title: "t",
  setup: [{ do: "settle", seconds: 0.01 }],
  steps: [
    { do: "click", target: T("A") },
    { do: "click", target: T("B") },
    { do: "click", target: T("C") },
  ],
  still_at: "end",
  annotate: { target: T("B"), caption: "caption here" },
  ...over,
});
const run = (backend: any, e: any, side = "before", defaults: any = { fps: 30 }, video = false) =>
  runEntry(backend, e, { outDir: join(dir, "out-" + e.id + side), workDir: join(dir, "work"), side, defaults, video });
const idx = (calls: string[], s: string) => calls.findIndex((c) => c === s || c.startsWith(s));

describe("runStep", () => {
  test("dispatches every step kind to the stage", async () => {
    const { stage, calls } = fake();
    await runStep(stage, { do: "navigate", to: "/x" });
    await runStep(stage, { do: "click", target: T("A") });
    await runStep(stage, { do: "hover", target: T("A") });
    await runStep(stage, { do: "type", target: T("A"), text: "hi" });
    await runStep(stage, { do: "key", keys: "Escape" });
    await runStep(stage, { do: "wait_for", target: T("A"), state: "gone", timeout_s: 1 });
    await runStep(stage, { do: "settle", seconds: 0.2 });
    expect(calls).toEqual(["navigate:/x", "click:A", "hover:A", "type:A:hi", "key:Escape", "waitFor:A:gone", "settle:0.2"]);
  });
  test("optional step with a missing target is skipped", async () => {
    const { stage, calls } = fake({ rects: { Gone: null } });
    await runStep(stage, { do: "click", target: T("Gone"), optional: true });
    expect(calls.some((c) => c.startsWith("click:"))).toBe(false);
  }, 15_000);
  test("optional step with a present target runs", async () => {
    const { stage, calls } = fake();
    await runStep(stage, { do: "click", target: T("Here"), optional: true });
    expect(calls).toContain("click:Here");
  });
  test("non-optional step is not skipped when rect is null", async () => {
    const { stage, calls } = fake({ rects: { Gone: null } });
    await runStep(stage, { do: "click", target: T("Gone") });
    expect(calls).toContain("click:Gone");
  });
  test("unknown step kind throws naming it", async () => {
    const { stage } = fake();
    await expect(runStep(stage, { do: "teleport" })).rejects.toThrow(/teleport/);
  });
});

describe("runEntry", () => {
  stillTest("defaults.setup runs before entry.setup, both before the walk", async () => {
    const f = fake();
    await run(f.backend, entry(), "before", { fps: 30, setup: [{ do: "click", target: T("Default") }] });
    const setups = f.calls.filter((c) => c.startsWith("runSetup:")).join("|");
    expect(setups).toContain("Default");
    expect(setups).toContain("settle");
    expect(setups.indexOf("Default")).toBeLessThan(setups.indexOf("settle"));
    expect(idx(f.calls, "reset")).toBeLessThan(idx(f.calls, "runSetup:"));
    expect(f.calls.lastIndexOf(f.calls.filter((c) => c.startsWith("runSetup:")).at(-1)!)).toBeLessThan(idx(f.calls, "walk:start"));
  });

  stillTest("still is taken right after step still_at (index)", async () => {
    const f = fake();
    await run(f.backend, entry({ still_at: 1, id: "UNIT-IDX" }));
    const rec = f.calls.slice(idx(f.calls, "walk:start"));
    const stillAt = rec.indexOf("still");
    const before = rec.slice(0, stillAt).filter((c) => c.startsWith("click:"));
    const after = rec.slice(stillAt).filter((c) => c.startsWith("click:"));
    expect(before).toEqual(["click:A", "click:B"]);
    expect(after).toEqual(["click:C"]);
    expect(rec.filter((c) => c === "still").length).toBe(1);
  });

  stillTest("still_at end takes the still after the last step", async () => {
    const f = fake();
    await run(f.backend, entry({ id: "UNIT-END" }));
    const rec = f.calls.slice(idx(f.calls, "walk:start"));
    expect(rec.lastIndexOf("click:C")).toBeLessThan(rec.indexOf("still"));
    expect(rec.filter((c) => c === "still").length).toBe(1);
  });

  stillTest("lead-in settle precedes the first step", async () => {
    const f = fake();
    await run(f.backend, entry({ id: "UNIT-LEAD" }));
    const rec = f.calls.slice(idx(f.calls, "walk:start"));
    expect(rec.findIndex((c) => c.startsWith("settle:"))).toBeLessThan(rec.indexOf("click:A"));
  });

  stillTest("stills mode: <ID>-<side>.png only, nothing recorded, no frame data in the record", async () => {
    const f = fake();
    const out = join(dir, "out-names");
    const rec = await runEntry(f.backend, entry({ id: "UNIT-NAME" }), { outDir: out, workDir: join(dir, "work"), side: "after", defaults: { fps: 30 } });
    expect(readdirSync(out)).toEqual(["UNIT-NAME-after.png"]);
    expect(f.calls.some((c) => c.startsWith("record:"))).toBe(false);
    expect(rec).toEqual({ rows: ["UNIT-001"], title: "t", caption: "caption here", mode: "stills", png: "UNIT-NAME-after.png", stills: ["UNIT-NAME-after.png"] });
  });

  stillTest("extra stills are taken after their step and named <ID>-<side>-<name>.png", async () => {
    const f = fake();
    const out = join(dir, "out-extra");
    const e = entry({ id: "UNIT-EXTRA", stills: [
      { after_step: 0, name: "menu-open", annotate: { target: T("A"), caption: "menu is open" } },
      { after_step: 2, name: "same-box" },
    ] });
    const rec = await runEntry(f.backend, e, { outDir: out, workDir: join(dir, "work"), side: "before", defaults: { fps: 30 } });
    expect(rec.stills).toEqual(["UNIT-EXTRA-before.png", "UNIT-EXTRA-before-menu-open.png", "UNIT-EXTRA-before-same-box.png"]);
    expect(readdirSync(out).sort()).toEqual([...rec.stills].sort());
    const walk = f.calls.slice(idx(f.calls, "walk:start")).filter((c) => c === "still" || c.startsWith("click:") || c.startsWith("rect:"));
    // after step 0: boxed on A; after step 2: the entry's own box (B); at the end: the main still (B)
    expect(walk).toEqual(["click:A", "rect:A", "still", "click:B", "click:C", "rect:B", "still", "rect:B", "still"]);
  });

  stillTest("an extra still whose target is absent fails the entry naming the file", async () => {
    const f = fake({ rects: { Gone: null } });
    const e = entry({ id: "UNIT-GONE", stills: [{ after_step: 0, name: "x", annotate: { target: T("Gone"), caption: "c" } }] });
    await expect(run(f.backend, e)).rejects.toThrow(/UNIT-GONE-before-x\.png/);
  });

  describe.skipIf(!VIDEO)("video mode (off by owner order of 2026-12-21; LUCID_PARITY_VIDEO_TESTS=1 runs these)", () => {
    stillTest("output names are <ID>-<side>.mp4 and .png, record names match", async () => {
      const f = fake();
      const out = join(dir, "out-names-video");
      const rec = await runEntry(f.backend, entry({ id: "UNIT-NAME" }), { outDir: out, workDir: join(dir, "work"), side: "after", defaults: { fps: 30 }, video: true });
      expect(existsSync(join(out, "UNIT-NAME-after.mp4"))).toBe(true);
      expect(existsSync(join(out, "UNIT-NAME-after.png"))).toBe(true);
      expect(rec.mp4).toBe("UNIT-NAME-after.mp4");
      expect(rec.png).toBe("UNIT-NAME-after.png");
      expect(rec.frames).toBe(60);
    });

    stillTest("frame-stepped backend reporting a different frame count makes runEntry throw", async () => {
      const f = fake({ frameStepped: true, reportFrames: 59, clipFrames: 60 });
      await expect(run(f.backend, entry({ id: "UNIT-FRAMES" }), "before", { fps: 30 }, true)).rejects.toThrow(/frames|59|60/);
    });

    stillTest("a live backend with a differing frame count does not throw", async () => {
      const f = fake({ frameStepped: false, reportFrames: 59, clipFrames: 60 });
      const rec = await run(f.backend, entry({ id: "UNIT-LIVE" }), "before", { fps: 30 }, true);
      expect(rec.frames).toBe(60);
    });
  });

  stillTest("approximate rect yields box_approximate true; exact rect omits it", async () => {
    const a = fake({ rects: { B: { x: 100, y: 80, w: 200, h: 100, approximate: true } } });
    expect((await run(a.backend, entry({ id: "UNIT-APPROX" }))).box_approximate).toBe(true);
    const b = fake();
    expect((await run(b.backend, entry({ id: "UNIT-EXACT" }))).box_approximate).toBeFalsy();
  });
});

describe("scroll step", () => {
  const withScroll = () => {
    const f = fake();
    (f.stage as any).scroll = async (o: any) => { f.calls.push(`scroll:${o.target?.name ?? ""}:${o.container?.name ?? ""}:${o.dy ?? ""}:${o.seconds ?? ""}`); };
    return f;
  };
  test("runStep hands target, container, dy and seconds to stage.scroll", async () => {
    const { stage, calls } = withScroll();
    await runStep(stage, { do: "scroll", target: T("Deep") });
    await runStep(stage, { do: "scroll", container: T("List"), dy: 400, seconds: 1 });
    await runStep(stage, { do: "scroll", dy: -120 });
    expect(calls).toEqual(["scroll:Deep:::", "scroll::List:400:1", "scroll:::-120:"]);
  });
  test("an optional scroll by delta is skipped when its container is absent", async () => {
    const { stage, calls } = withScroll();
    (stage as any).rect = async () => null;
    await runStep(stage, { do: "scroll", container: T("Gone"), dy: 100, optional: true });
    expect(calls).toEqual([]);
  }, 15_000);
  test("native: a scroll by delta is refused as unsupported, without touching the app", async () => {
    const b = createNativeBackend({ cmd: "true" });
    await expect(b.__stage.scroll({ dy: 200 })).rejects.toThrow(/unsupported on native/);
  });
});

describe("revealTarget (scroll into view before click, hover, type)", () => {
  test("scrolls each container the plan names, re-resolves, and returns the in-view resolution", async () => {
    const log: string[] = [];
    let y = 2400; // the control starts far below a 900 px viewport
    const r = await revealTarget(
      async () => { log.push(`resolve:${y}`); return { css: "#deep", rect: { x: 0, y, w: 10, h: 10 } }; },
      async (res: any) => (res.rect.y > 900 ? { css: "#pane", dy: res.rect.y - 450 } : null),
      async (st: any) => { log.push(`scroll:${st.css}:${st.dy}`); y -= st.dy; },
    );
    expect(log).toEqual(["resolve:2400", "scroll:#pane:1950", "resolve:450"]);
    expect(r.rect.y).toBe(450);
  });
  test("a target already in view is not scrolled", async () => {
    let scrolls = 0;
    await revealTarget(async () => ({ rect: { y: 10 } }), async () => null, async () => { scrolls++; });
    expect(scrolls).toBe(0);
  });
  test("gives up after a bounded number of scrolls when the plan never settles", async () => {
    let scrolls = 0;
    await revealTarget(async () => ({}), async () => ({ css: null, dy: 1 }), async () => { scrolls++; });
    expect(scrolls).toBe(6);
  });
});

describe("in-page scroll plan (headless Chromium)", () => {
  const CHROMIUM = process.env.LUCID_PARITY_CHROMIUM ?? "/usr/bin/chromium";
  testNeeding([CHROMIUM], "finds the pane to scroll, by how much, and ends with the control in view", async () => {
    const puppeteer = createRequire(join(import.meta.dir, "..", "..", "..", "package.json"))("puppeteer-core");
    const browser = await puppeteer.launch({ executablePath: CHROMIUM, headless: true, pipe: true, userDataDir: join(dir, "chromium-plan"), args: ["--disable-gpu", "--no-first-run", "--window-size=800,600"] });
    try {
      const page = await browser.newPage();
      await page.setViewport({ width: 800, height: 600 });
      await page.setContent(`<body style="margin:0;overflow:hidden"><div style="height:100px"></div>
        <div id="pane" style="height:300px;overflow-y:auto"><div style="height:2000px"></div><button id="b">Deep</button><div style="height:500px"></div></div></body>`);
      const plan = (apply: boolean) => page.evaluate(`(${SCROLL_PLAN}).call(document.querySelector("#b"), ${apply})`);
      const inPane = () => page.evaluate(`(() => { const r = document.querySelector("#b").getBoundingClientRect(), p = document.querySelector("#pane").getBoundingClientRect(); const m = r.top + r.height / 2; return m >= p.top && m < p.bottom && m < innerHeight; })()`);
      expect(await inPane()).toBe(false);
      const first: any = await plan(false);
      expect(first.css).toBe("#pane");
      expect(first.dy).toBeGreaterThan(1700);
      expect(await page.evaluate(`document.querySelector("#pane").scrollTop`)).toBe(0); // planning moves nothing
      expect(await plan(true)).toEqual({ applied: true });
      expect(await inPane()).toBe(true);
      expect(await plan(false)).toBeNull();
      // scroll step by delta: the named control's nearest scrolling ancestor is the container
      expect(await page.evaluate(`(${SCROLLER}).call(document.querySelector("#b"), null)`)).toBe("#pane");
      const y0: any = await page.evaluate(`document.querySelector("#pane").scrollTop`);
      await page.evaluate(`(${SCROLLER}).call(document.querySelector("#b"), -150)`);
      expect(await page.evaluate(`document.querySelector("#pane").scrollTop`)).toBe(y0 - 150);
      // a page that scrolls as a whole: css null names the page
      await page.setContent(`<body style="margin:0"><div style="height:3000px"></div><button id="b">Deep</button></body>`);
      const whole: any = await plan(false);
      expect(whole.css).toBeNull();
      expect(whole.dy).toBeGreaterThan(2000);
    } finally { await browser.close(); }
  }, 60_000);
});

describe("navigate stays on the run's engine origin", () => {
  const E = "http://127.0.0.1:7841/";
  test("paths and same-origin URLs resolve against the engine", () => {
    expect(engineHref("/phone", E)).toBe("http://127.0.0.1:7841/phone");
    expect(engineHref("phone?x=1#top", E)).toBe("http://127.0.0.1:7841/phone?x=1#top");
    expect(engineHref("http://127.0.0.1:7841/a/b", E)).toBe("http://127.0.0.1:7841/a/b");
  });
  for (const to of ["http://127.0.0.1:7842/", "http://localhost:7841/", "https://127.0.0.1:7841/", "https://example.com/", "//example.com/x", "javascript:alert(1)", "file:///etc/passwd", "data:text/html,x", "http://127.0.0.1:7841@example.com/"]) {
    test(`refuses ${to}`, () => { expect(() => engineHref(to, E)).toThrow(/refused|not a URL/); });
  }
});

describe("run hygiene (lifecycle)", () => {
  const profileDir = (name: string) => { const p = join(dir, name); mkdirSync(p, { recursive: true }); return p; };
  const deadPid = () => spawnSync("true").pid;
  test("the memory guard refuses under the floor, naming the figure, and passes at or over it", () => {
    const info = (gb: number) => `MemTotal:       131000000 kB\nMemFree:         1000000 kB\nMemAvailable:   ${Math.round(gb * 1048576)} kB\nBuffers: 1 kB\n`;
    expect(() => assertMemory(8, info(7.9))).toThrow(/only 7 GB .* under the 8 GB/);
    expect(() => assertMemory(8, info(8))).not.toThrow();
    expect(() => assertMemory(8, info(41.3))).not.toThrow();
  });
  test("runs on two ports that share a work dir each get their own engine state back", () => {
    const work = profileDir("shared-work");
    const run = (port: number, says: string) => {
      const root = profileDir(`engine-${port}`);
      writeFileSync(join(root, "settings.json"), says);
      return { root, state: engineState(root, work, port) };
    };
    const a = run(7841, "a"), b = run(7842, "b");
    a.state.save();
    b.state.save();
    writeFileSync(join(a.root, "settings.json"), "changed by an entry");
    a.state.load();
    expect(readFileSync(join(a.root, "settings.json"), "utf8")).toBe("a");
  });
  testNeeding(["true", "symlinks"], "a lock whose process is gone is cleared", () => {
    const p = profileDir("prof-stale");
    symlinkSync(`${hostname()}-${deadPid()}`, join(p, "SingletonLock"));
    symlinkSync("cookie", join(p, "SingletonCookie"));
    expect(clearStaleProfileLock(p)).toBe(true);
    expect(() => readlinkSync(join(p, "SingletonLock"))).toThrow();
    expect(() => readlinkSync(join(p, "SingletonCookie"))).toThrow();
    expect(clearStaleProfileLock(p)).toBe(false); // nothing left to clear
  });
  testNeeding(["symlinks"], "a lock held by a live process on this profile is refused by PID and the process is not signalled", async () => {
    const p = profileDir("prof-live");
    const withArg = spawn(process.execPath, ["-e", "setTimeout(() => {}, 30000)", `--user-data-dir=${p}`], { stdio: "ignore" }); // the profile path is in its argv, as in Chromium's
    try {
      symlinkSync(`${hostname()}-${withArg.pid}`, join(p, "SingletonLock"));
      expect(() => clearStaleProfileLock(p)).toThrow(new RegExp(`PID ${withArg.pid}\\b`));
      expect(readlinkSync(join(p, "SingletonLock"))).toBe(`${hostname()}-${withArg.pid}`);
      expect(pidAlive(withArg.pid!)).toBe(true);
    } finally { withArg.kill(); }
  });
  testNeeding(["symlinks", "procfs"], "a lock whose PID now belongs to a process that does not use the profile is stale", () => {
    const p = profileDir("prof-reused");
    symlinkSync(`${hostname()}-${process.pid}`, join(p, "SingletonLock")); // this test runner: alive, unrelated
    expect(clearStaleProfileLock(p)).toBe(true);
  });
  testNeeding(["ss"], "a held port is refused naming the holder's PID; a free port passes", async () => {
    const srv = Bun.listen({ hostname: "127.0.0.1", port: 0, socket: { data() {} } });
    try {
      expect((await portHolder(srv.port))?.pid).toBe(process.pid);
      await expect(assertPortFree(srv.port, "QA engine")).rejects.toThrow(new RegExp(`port ${srv.port} \\(QA engine\\) is held by PID ${process.pid}\\b.*did not start`));
    } finally { srv.stop(true); }
    expect(await portHolder(srv.port)).toBeNull();
    await assertPortFree(srv.port, "QA engine");
  });
  testNeeding(["sh", "sleep", "posix"], "killStarted ends a tracked group, its grandchild included, and leaves untracked processes alone", async () => {
    const group = spawn("sh", ["-c", "sleep 30 & echo $!; wait"], { detached: true, stdio: ["ignore", "pipe", "ignore"] });
    const [line] = await once(group.stdout!, "data");
    const grandchild = Number(String(line));
    const gone = once(group, "exit");
    const kept = spawn("sleep", ["30"], { detached: true, stdio: "ignore" });
    const bystander = spawn("sleep", ["30"], { stdio: "ignore" });
    try {
      track(group, { group: true });
      track(kept, { group: true });
      untrack(kept); // what --keep does to the engine
      expect(signalStarted(bystander, "SIGKILL")).toBe(false); // never tracked: never signalled
      killStarted();
      await gone;
      for (let i = 0; i < 200 && pidAlive(grandchild); i++) await Bun.sleep(10); // a real process: the kernel reaps the orphan a moment after the signal
      expect(pidAlive(grandchild)).toBe(false);
      expect(pidAlive(kept.pid!)).toBe(true);
      expect(pidAlive(bystander.pid!)).toBe(true);
    } finally { kept.kill("SIGKILL"); bystander.kill("SIGKILL"); }
  });
});

describe("optional steps skip on any resolve failure", () => {
  for (const msg of ["#deep: not found or outside the viewport (scroll to it first)", 'target not found: {"role":"button","name":"Hidden"}']) {
    test(`skips and logs when the stage fails with "${msg.slice(0, 30)}"`, async () => {
      const { stage } = fake(); // rect finds the target: it exists, but is hidden or off screen
      (stage as any).click = async () => { throw new Error(msg); };
      const log: string[] = [];
      await runStep(stage, { do: "click", target: T("Hidden"), optional: true }, (s: string) => log.push(s));
      expect(log.length).toBe(1);
      expect(log[0]).toContain("skip optional click");
      expect(log[0]).toContain("Hidden");
      expect(log[0]).toContain(msg);
    });
  }
  test("an absent target is skipped with a log line too", async () => {
    const { stage, calls } = fake({ rects: { Gone: null } });
    const log: string[] = [];
    await runStep(stage, { do: "hover", target: T("Gone"), optional: true }, (s: string) => log.push(s));
    expect(calls.some((c) => c.startsWith("hover:"))).toBe(false);
    expect(log).toEqual([expect.stringMatching(/skip optional hover .*Gone.*target absent/)]);
  }, 15_000);
  test("the same resolve failure on a step that is not optional still throws", async () => {
    const { stage } = fake();
    (stage as any).click = async () => { throw new Error("#deep: not found or outside the viewport (scroll to it first)"); };
    await expect(runStep(stage, { do: "click", target: T("Hidden") }, () => {})).rejects.toThrow(/outside the viewport/);
  });
  test("an optional step that fails for another reason still throws", async () => {
    const { stage } = fake();
    (stage as any).click = async () => { throw new Error("Protocol error: Target closed"); };
    await expect(runStep(stage, { do: "click", target: T("Here"), optional: true }, () => {})).rejects.toThrow(/Target closed/);
  });
});

describe("pointer at a point of the target, drag, held keys", () => {
  const withInput = () => {
    const f = fake();
    const s = f.stage as any;
    s.click = async (t: any, at: any) => { f.calls.push(`click:${t.name}:${at ? `${at.x},${at.y}` : "center"}`); };
    s.hover = async (t: any, at: any) => { f.calls.push(`hover:${t.name}:${at ? `${at.x},${at.y}` : "center"}`); };
    s.drag = async (t: any, at: any, to: any, sec: number) => { f.calls.push(`drag:${t.name}:${at ? `${at.x},${at.y}` : "center"}>${to.x},${to.y}:${sec}`); };
    s.keyDown = async (k: string) => { f.calls.push(`down:${k}`); };
    s.keyUp = async (k: string) => { f.calls.push(`up:${k}`); };
    return f;
  };
  test("pointIn maps fractions onto the box and defaults to the center", () => {
    const box = { x: 100, y: 50, w: 400, h: 200 };
    expect(pointIn(box)).toEqual([300, 150]);
    expect(pointIn(box, { x: 0.5, y: 0.62 })).toEqual([300, 174]);
    expect(pointIn(box, { x: 0, y: 1 })).toEqual([100, 250]);
  });
  test("runStep passes at to click and hover, and at, to, seconds to drag", async () => {
    const { stage, calls } = withInput();
    await runStep(stage, { do: "click", target: T("Canvas"), at: { x: 0.5, y: 0.62 } });
    await runStep(stage, { do: "click", target: T("Canvas") });
    await runStep(stage, { do: "hover", target: T("Canvas"), at: { x: 0.1, y: 0.9 } });
    await runStep(stage, { do: "drag", target: T("Canvas"), at: { x: 0.2, y: 0.5 }, to: { x: 0.8, y: 0.5 }, seconds: 1.5 });
    await runStep(stage, { do: "drag", target: T("Canvas"), to: { x: 1, y: 1 } });
    expect(calls).toEqual(["click:Canvas:0.5,0.62", "click:Canvas:center", "hover:Canvas:0.1,0.9", "drag:Canvas:0.2,0.5>0.8,0.5:1.5", "drag:Canvas:center>1,1:0.8"]);
  });
  test("key_down holds across later steps until key_up", async () => {
    const { stage, calls } = withInput();
    const log: string[] = [];
    await runSteps(stage, [{ do: "key_down", keys: "w" }, { do: "settle", seconds: 2 }, { do: "key_up", keys: "w" }], undefined, (s: string) => log.push(s));
    expect(calls).toEqual(["down:w", "settle:2", "up:w"]);
    expect(log).toEqual([]);
  });
  test("keys still held at the end of the steps are released, last pressed first, and logged", async () => {
    const { stage, calls } = withInput();
    const log: string[] = [];
    await runSteps(stage, [{ do: "key_down", keys: "w" }, { do: "key_down", keys: "Shift" }, { do: "key_down", keys: "a" }, { do: "key_up", keys: "a" }, { do: "settle", seconds: 1 }], undefined, (s: string) => log.push(s));
    expect(calls).toEqual(["down:w", "down:Shift", "down:a", "up:a", "settle:1", "up:Shift", "up:w"]);
    expect(log.length).toBe(2);
    expect(log[0]).toContain("released held key Shift");
  });
  test("a failing step still releases the held keys", async () => {
    const { stage, calls } = withInput();
    (stage as any).settle = async () => { throw new Error("boom"); };
    await expect(runSteps(stage, [{ do: "key_down", keys: "w" }, { do: "settle", seconds: 1 }], undefined, () => {})).rejects.toThrow("boom");
    expect(calls).toEqual(["down:w", "up:w"]);
  });
  stillTest("runEntry releases a key the entry forgot, before the walk ends", async () => {
    const f = withInput();
    await run(f.backend, entry({ id: "UNIT-HELD", steps: [{ do: "key_down", keys: "w" }, { do: "settle", seconds: 0.1 }], annotate: { box: [10, 10, 50, 50], caption: "c" } }));
    expect(f.calls.indexOf("up:w")).toBeGreaterThan(f.calls.indexOf("down:w"));
    expect(f.calls.indexOf("up:w")).toBeLessThan(f.calls.indexOf("walk:end"));
  });
  test("runSteps reports each finished step index to after()", async () => {
    const { stage } = withInput();
    const seen: number[] = [];
    await runSteps(stage, [{ do: "settle", seconds: 1 }, { do: "settle", seconds: 1 }], async (i: number) => { seen.push(i); });
    expect(seen).toEqual([0, 1]);
  });
});

describe("new step kinds dispatch (F)", () => {
  let fdir: string;
  beforeAll(() => {
    fdir = mkdtempSync(join(tmpdir(), "parity-drv-fix-"));
    for (const f of ["a.png", "note.txt", "img.png"]) writeFileSync(join(fdir, f), "x");
  });
  test("wheel, upload, drop, paste, resize and drag button reach the stage", async () => {
    const f = fake();
    const T = (name: string) => ({ role: "button", name });
    const ctx = { fixtureDir: fdir };
    await runStep(f.stage, { do: "wheel", target: T("Grid"), dy: 200, dx: 10 }, console.error, ctx);
    await runStep(f.stage, { do: "upload", target: T("Drop"), files: ["a.png", "img.png"] }, console.error, ctx);
    await runStep(f.stage, { do: "drop", target: T("Drop"), file: "a.png" }, console.error, ctx);
    await runStep(f.stage, { do: "paste", target: T("Box"), text: "hi" }, console.error, ctx);
    await runStep(f.stage, { do: "paste", target: T("Box"), file: "img.png" }, console.error, ctx);
    await runStep(f.stage, { do: "resize", width: 390, height: 844 }, console.error, ctx);
    await runStep(f.stage, { do: "drag", target: T("Card"), to: { x: 0.9, y: 0.1 }, button: "right" }, console.error, ctx);
    expect(f.calls).toEqual([
      "wheel:Grid:200:10",
      `upload:Drop:${realpathSync(join(fdir, "a.png"))},${realpathSync(join(fdir, "img.png"))}`,
      `drop:Drop:${realpathSync(join(fdir, "a.png"))}`,
      "paste:Box:hi",
      `paste:Box:${realpathSync(join(fdir, "img.png"))}`,
      "resize:390x844",
      "drag:Card:right",
    ]);
  });
  test("type { fixture } types the fixture's absolute path", async () => {
    const f = fake();
    await runStep(f.stage, { do: "type", target: { role: "textbox", name: "Path" }, text: { fixture: "note.txt" } }, console.error, { fixtureDir: fdir });
    expect(f.calls).toEqual([`type:Path:${realpathSync(join(fdir, "note.txt"))}`]);
  });
  test("a fixture that escapes the manifest folder is refused, the stage is not touched", async () => {
    const f = fake();
    await expect(runStep(f.stage, { do: "drop", target: { role: "button", name: "x" }, file: "../a.png" }, console.error, { fixtureDir: fdir })).rejects.toThrow(/escapes the manifest folder/);
    expect(f.calls).toEqual([]);
  });
  test("a fixture step without a fixtureDir fails clearly", async () => {
    const f = fake();
    await expect(runStep(f.stage, { do: "upload", target: { role: "button", name: "x" }, files: ["a.png"] }, console.error)).rejects.toThrow(/needs the manifest folder/);
  });
});

describe("resize restores the default size after the entry's stills (F)", () => {
  stillTest("stage.resize(default) runs once, after the end still", async () => {
    const f = fake();
    const e = entry({ id: "UNIT-RESIZE", steps: [{ do: "resize", width: 390, height: 844 }, { do: "click", target: { role: "button", name: "A" } }], still_at: "end", annotate: { target: { role: "button", name: "A" }, caption: "c" } });
    await runEntry(f.backend, e, { outDir: join(dir, "out-resize"), workDir: join(dir, "work"), side: "before", defaults: { fps: 30, width: 1440, height: 900 } });
    const resizes = f.calls.filter((c) => c.startsWith("resize:"));
    expect(resizes).toEqual(["resize:390x844", "resize:1440x900"]);
    expect(f.calls.indexOf("resize:1440x900")).toBeGreaterThan(f.calls.indexOf("still"));
  });
  stillTest("an entry without resize never calls stage.resize", async () => {
    const f = fake();
    await run(f.backend, entry({ id: "UNIT-NORESIZE" }));
    expect(f.calls.some((c) => c.startsWith("resize:"))).toBe(false);
  });
});

// puppeteer.launch here and above uses pipe: true. Over the DevTools websocket, Bun loses the connection (close 1006,
// Chromium still alive) in about a third of runs, and every later test fails with "detached Frame".
describe("target resolution (headless Chromium)", () => {
  const CHROMIUM = process.env.LUCID_PARITY_CHROMIUM ?? "/usr/bin/chromium";
  let browser: any, page: any, cdp: any;
  beforeAll(async () => {
    if (!existsSync(CHROMIUM)) return;
    const puppeteer = createRequire(join(import.meta.dir, "..", "..", "..", "package.json"))("puppeteer-core");
    browser = await puppeteer.launch({ executablePath: CHROMIUM, headless: true, pipe: true, userDataDir: join(dir, "chromium-resolve"), args: ["--disable-gpu", "--no-first-run"] });
    page = await browser.newPage();
    cdp = await page.createCDPSession();
    await cdp.send("DOM.enable");
    await cdp.send("Accessibility.enable");
  }, 60_000);
  afterAll(async () => { await browser?.close(); });
  const send = (m: string, p?: object) => cdp.send(m, p);
  const idOf = async (t: object) => page.evaluate((css: string) => document.querySelector(css)!.id, (await resolveTarget(send, t)).css);
  /** A session on which the page rewrites #box right after each of the first `times` selector queries, so the node ids just returned are dead. */
  const rewriting = (times: number) => async (m: string, p?: object) => {
    const r = await cdp.send(m, p);
    if (m === "DOM.querySelectorAll" && times-- > 0) await page.evaluate(`document.querySelector("#box").innerHTML = '<div id="live">x</div>'`);
    return r;
  };
  const streaming = () => page.setContent(`<div id="box"><div id="live">x</div></div>`);
  const LIVE = { role: "button", name: "not an accessible name", selector: "#live" };

  testNeeding([CHROMIUM], "an exact name, ignoring case and outer space, beats an earlier substring match", async () => {
    await page.setContent(`<button id="about">About LUCID Agent IDE</button><button id="card">Lucid agent</button>`);
    expect(await idOf({ role: "button", name: " LUCID Agent " })).toBe("card");
  });
  testNeeding([CHROMIUM], "a substring still resolves when no name matches exactly", async () => {
    await page.setContent(`<button id="about">About LUCID Agent IDE</button>`);
    expect(await idOf({ role: "button", name: "lucid agent" })).toBe("about");
  });
  testNeeding([CHROMIUM], "a node replaced under the selector fallback reads as not found, not as a protocol error", async () => {
    await streaming();
    expect(await resolveTarget(rewriting(1), LIVE, { optional: true })).toBeFalsy();
    await streaming();
    await expect(resolveTarget(rewriting(1), LIVE)).rejects.toThrow(/^target not found/);
  });
  testNeeding([CHROMIUM], "wait_for visible keeps polling across a replaced node and then finds it", async () => {
    await streaming();
    const s = rewriting(2);
    let ticks = 0;
    await pollTarget((t: object, o: object) => resolveTarget(s, t, o), LIVE, "visible", 5, async () => { ticks++; });
    expect(ticks).toBe(2);
  });
  testNeeding([CHROMIUM], "wait_for gone does not take a replaced node for a gone one", async () => {
    await streaming();
    const s = rewriting(Infinity); // the element is on the page the whole time, under a new node on every look
    await expect(pollTarget((t: object, o: object) => resolveTarget(s, t, o), LIVE, "gone", 0.3, () => Bun.sleep(50))).rejects.toThrow(/wait_for gone timed out/);
  });
});

describe("web storage of the app origin (headless Chromium, a stand-in engine)", () => {
  const CHROMIUM = process.env.LUCID_PARITY_CHROMIUM ?? "/usr/bin/chromium";
  // The stand-in app: a button names what web storage held when the page loaded, and a click leaves a value in both
  // stores. It also remembers a first run, as the real app does with its one-time suggestions.
  const APP = `<!doctype html><input id="input"><button id="leak">Leak</button><script>
    const b = document.createElement("button");
    b.textContent = "stored " + ["lucid.seen", "lucid.leak"].map((k) => k + "=" + localStorage.getItem(k)).join(" ") + " session=" + sessionStorage.getItem("lucid.leak");
    document.body.append(b);
    localStorage.setItem("lucid.seen", localStorage.getItem("lucid.seen") === null ? "first-run" : "again");
    document.querySelector("#leak").onclick = () => { localStorage.setItem("lucid.leak", "1"); sessionStorage.setItem("lucid.leak", "1"); };
  </script>`;
  testNeeding([CHROMIUM, "ss"], "each entry, and each run on the same work dir, starts from the storage the priming left", async () => {
    const server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: (req) => new URL(req.url).pathname === "/" ? new Response(APP, { headers: { "content-type": "text/html" } }) : new Response("not found", { status: 404 }) });
    const free = Bun.listen({ hostname: "127.0.0.1", port: 0, socket: { data() {} } });
    const cdpPort = free.port;
    free.stop(true);
    const ctx = { workDir: join(dir, "storage-run"), width: 800, height: 600, fps: 30, theme: "dark", fixedTime: "2026-01-02T03:04:05Z", port: cdpPort - 1500, engineUrl: server.url.href, log: () => {} };
    const stored = async (backend: any) => (await backend.inspectEntry({ steps: [] })).tree.map((n: any) => n.name).find((n: string) => n.startsWith("stored "));
    let backend = createElectronBackend();
    try {
      await backend.open(ctx);
      await backend.reset({});
      const first = await stored(backend);
      expect(first).toContain("lucid.leak=null session=null");
      expect(first).not.toContain("lucid.seen=null"); // what the priming launches remembered stays
      await backend.runSetup([{ do: "click", target: { role: "button", name: "Leak" } }]);
      await backend.reset({});
      expect(await stored(backend)).toBe(first);
      await backend.runSetup([{ do: "click", target: { role: "button", name: "Leak" } }]);
      await backend.close();
      backend = createElectronBackend();
      await backend.open(ctx);
      await backend.reset({});
      expect(await stored(backend)).toBe(first);
    } finally { await backend.close(); server.stop(true); }
  }, 180_000);
});

describe("paste and inspect in a real page (headless Chromium, a stand-in engine)", () => {
  const CHROMIUM = process.env.LUCID_PARITY_CHROMIUM ?? "/usr/bin/chromium";
  // Each heading shows what a field holds, so the accessible tree reports it. "Own" takes over its paste, as a composer
  // does with files; "Plain" lets the browser do it.
  const APP = `<!doctype html><input aria-label="Plain"><input aria-label="Own"><p role="button">Label</p><h1></h1><h2></h2><script>
    const [plain, own] = document.querySelectorAll("input"), show = () => { document.querySelector("h1").textContent = "plain=" + plain.value; document.querySelector("h2").textContent = "own=" + own.value; };
    plain.oninput = own.oninput = show;
    own.onpaste = (e) => { e.preventDefault(); own.value += "handled:" + e.clipboardData.getData("text/plain"); show(); };
    show();
  </script>`;
  let server: any, backend: any;
  beforeAll(async () => {
    if (!existsSync(CHROMIUM)) return;
    server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: () => new Response(APP, { headers: { "content-type": "text/html" } }) });
    const free = Bun.listen({ hostname: "127.0.0.1", port: 0, socket: { data() {} } });
    const cdpPort = free.port;
    free.stop(true);
    backend = createElectronBackend();
    await backend.open({ workDir: join(dir, "paste-run"), width: 800, height: 600, fps: 30, theme: "dark", fixedTime: "2026-01-02T03:04:05Z", port: cdpPort - 1500, engineUrl: server.url.href, log: () => {} });
  }, 60_000);
  afterAll(async () => { await backend?.close(); server?.stop(true); });
  const box = (name: string) => ({ role: "textbox", name });
  const paste = (target: object, text: string) => backend.runSetup([{ do: "navigate", to: "/" }, { do: "paste", target, text }]);
  const headings = async () => (await backend.inspectEntry({ steps: [] })).tree.filter((n: any) => n.role === "heading").map((n: any) => n.name);

  testNeeding([CHROMIUM], "a text paste nobody cancels lands in the field", async () => {
    await paste(box("Plain"), "pasted words");
    expect(await headings()).toEqual(["plain=pasted words", "own="]);
  }, 60_000);
  testNeeding([CHROMIUM], "a text paste the page handles itself is not inserted a second time", async () => {
    await paste(box("Own"), "words");
    expect(await headings()).toEqual(["plain=", "own=handled:words"]);
  }, 60_000);
  testNeeding([CHROMIUM], "a text paste into something that cannot take focus fails and types nowhere else", async () => {
    await backend.runSetup([{ do: "navigate", to: "/" }, { do: "click", target: box("Plain") }]);
    await expect(backend.runSetup([{ do: "paste", target: { role: "button", name: "Label" }, text: "words" }])).rejects.toThrow(/did not take focus/);
    expect(await headings()).toEqual(["plain=", "own="]);
  }, 60_000);
  testNeeding([CHROMIUM], "inspect runs a live entry's steps on the live stage: the page has no virtual clock", async () => {
    await backend.runSetup([{ do: "navigate", to: "/" }]);
    const { failed } = await backend.inspectEntry({ steps: [{ do: "settle", seconds: 0.1 }], live: "clock" });
    expect(failed).toBeNull();
  }, 60_000);
});
