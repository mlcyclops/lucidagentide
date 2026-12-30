// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial, Linux: focus, keyboard, overlays, resizing, a quick user, and what a session without X11 gets.
// Real input through xdotool, so it needs a display of its own.
//
//   DISPLAY=:2 bun linux_checks.ts --bin <lucid-old-pages> [--wayland wayland-2] [--shots dir]

import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { rustApp } from "./apps.ts";
import { startEngine } from "./engine.ts";
import { tree } from "./processes.ts";

const arg = (name: string, or = ""): string => { const i = process.argv.indexOf(`--${name}`); return i < 0 ? or : process.argv[i + 1]!; };
const root = mkdtempSync(join(tmpdir(), "old-pages-")), BIN = arg("bin");
let failures = 0;
const check = (what: string, ok: boolean, more: unknown = ""): void => { if (!ok) failures++; console.log(`${ok ? "ok  " : "FAIL"} ${what}`, more); };
const until = async (f: () => unknown, ms = 15_000): Promise<boolean> => { for (const end = Date.now() + ms; Date.now() < end; await Bun.sleep(20)) if (await Promise.resolve(f()).catch(() => false)) return true; return false; };
const xdo = async (...a: (string | number)[]): Promise<string> => { const p = Bun.spawn(["xdotool", ...a.map(String)], { stderr: "ignore" }); await p.exited; return (await new Response(p.stdout).text()).trim(); };

const engine = await startEngine(root, Number(arg("port", "7831")));
const app = await rustApp(BIN, engine, root);
const events = (name: string) => app.events.filter((e) => e.ev === name);
const open = async (place: string): Promise<void> => { const n = events("load").length; app.send({ cmd: "open", place }); await until(() => events("load").length > n); await until(() => app.eval<boolean>(`!!document.getElementById("input")`)); };
const shot = async (name: string): Promise<void> => { if (arg("shots")) await Bun.spawn(["grim", join(arg("shots"), `${name}.png`)], { env: { ...process.env, WAYLAND_DISPLAY: arg("wayland") } }).exited; };
try {
  await open("preview");
  await until(() => app.eval<boolean>(`document.getElementById("preview")?.hidden === false`));
  await Bun.sleep(5000);
  const id = (await xdo("search", "--name", "^lucid old pages$")).split("\n").at(-1)!;
  const [, x, y] = /X=(-?\d+)\nY=(-?\d+)/.exec(await xdo("getwindowgeometry", "--shell", id))!.map(Number) as [number, number, number];
  // A compositor gives a new window the keyboard when it gets to it; a real pointer would, xdotool's does not.
  if (!(await until(async () => (await xdo("getactivewindow")) === id))) console.log("     the window is not the active one:", await xdo("getactivewindow"), id);
  const page = async (): Promise<void> => {
    const [px, py] = await app.eval<[number, number]>(`(() => { const r = document.getElementById("input").getBoundingClientRect(), z = devicePixelRatio; return [(r.x + r.width / 2) * z, (r.y + r.height / 2) * z]; })()`);
    await xdo("mousemove", Math.round(x + px), Math.round(y + 40 + py), "click", 1);
    await Bun.sleep(300);
  };
  const bar = async (): Promise<void> => { await xdo("mousemove", x + 560, y + 20, "click", 1); await Bun.sleep(300); };
  const typed = (): string => String(events("egui-text").at(-1)?.text ?? ""), draft = (): Promise<string> => app.eval(`document.getElementById("input").value`);

  const [overPage, overBar] = [[x + 700, y + 400], [x + 1300, y + 20]] as const;
  await page(); await xdo("mousemove", ...overBar); await xdo("type", "--delay", 40, "abc"); await until(async () => (await draft()) + typed() === "abc", 5000);
  check("after a click into the page it has the keyboard, wherever the mouse is", (await draft()) === "abc" && typed() === "", [await draft(), typed()]);
  await bar(); await xdo("mousemove", ...overPage); await xdo("type", "--delay", 40, "xyz"); await until(async () => (await draft()).length + typed().length === 6, 5000);
  check("after a click into egui's text field that has it, wherever the mouse is", typed() === "xyz" && (await draft()) === "abc", [await draft(), typed()]);
  await page(); await xdo("key", "Tab"); await xdo("key", "Escape"); await bar(); await xdo("type", "--delay", 40, "q"); await until(() => typed().includes("q"), 5000);
  check("Tab and Escape in the page do not hold the keyboard", typed().includes("q"), typed());

  const text = `clip ${Date.now()}`;
  await app.eval(`(document.getElementById("input").value = "", 1)`);
  await page(); await xdo("type", "--delay", 20, text); await until(async () => (await draft()) === text, 5000);
  await xdo("key", "ctrl+a", "ctrl+c"); await Bun.sleep(300);
  await bar(); await xdo("key", "ctrl+a", "ctrl+v");
  check("what is copied in the page can be pasted into egui", await until(() => typed() === text, 5000), typed());
  await xdo("key", "ctrl+a"); await xdo("type", "--delay", 20, "from egui"); if (!(await until(() => typed() === "from egui", 5000))) console.log("     egui has", typed()); await xdo("key", "ctrl+a", "ctrl+c"); await Bun.sleep(300);
  await page(); await xdo("key", "ctrl+a", "ctrl+v");
  check("and the other way round", await until(async () => (await draft()) === "from egui", 5000), await draft());

  const save = `(() => { const a = document.createElement("a"); a.href = URL.createObjectURL(new Blob(["hello"])); a.download = "note.txt"; document.body.append(a); a.click(); a.remove(); return 1; })()`;
  for (const [n, name] of [[1, "note.txt"], [2, "note (1).txt"]] as const) {
    await app.eval(save);
    await until(() => events("downloaded").length === n);
    const saved = events("downloaded").at(-1);
    check(`a download is saved as ${name}`, saved?.ok === true && String(saved.path).endsWith(`/${name}`) && readFileSync(String(saved.path), "utf8") === "hello", saved);
  }
  await app.eval(`(window.open("https://example.com/a", "_blank"), window.open("/index.html", "_blank"), 1)`);
  check("a web link goes to the app, the engine's own address nowhere", await until(() => events("outside").length === 1) && events("outside")[0]!.url === "https://example.com/a", events("outside"));

  app.send({ cmd: "cover", on: true });
  check("an egui window over the page is seen: the page makes room", await until(() => events("shown").at(-1)?.on === false));
  await Bun.sleep(500); await shot("cover");
  app.send({ cmd: "cover", on: false });
  check("and comes back after it", await until(() => events("shown").at(-1)?.on === true));

  const asked = Date.now();
  app.send({ cmd: "resize", w: 1000, h: 700 });
  check("the page follows a new window size", await until(() => app.eval<boolean>(`Math.abs(innerWidth * devicePixelRatio - 1000) < 3 && Math.abs(innerHeight * devicePixelRatio - 660) < 3`)), `${Date.now() - asked} ms`);
  await Bun.sleep(500); await shot("resized");

  await app.eval(`(window.lucid.win.close(), 1)`).catch(() => {});
  check("the window's own close button closes the view", await until(() => events("closed").length === 1), events("closed").at(-1)?.draft_chars);
  for (let i = 0; i < 10; i++) { app.send({ cmd: "open", place: "reports" }); await Bun.sleep(i * 60); app.send({ cmd: "close" }); await Bun.sleep(60); }
  await Bun.sleep(4000);
  check("ten hurried openings leave no process behind", tree(app.pid).length === 1, tree(app.pid).length);
  await open("reports");
  check("and it still opens", (await app.eval<number>("1")) === 1);
} catch (e) { failures++; console.error(String(e)); }
finally { await app.stop(); }

if (arg("wayland")) { // the same program in a session that has no X11
  const env = { ...process.env, WAYLAND_DISPLAY: arg("wayland"), GDK_BACKEND: "wayland" } as Record<string, string>;
  delete env.DISPLAY;
  const child = Bun.spawn([BIN], { env, stdin: "pipe", stdout: "pipe", stderr: "ignore" });
  child.stdin.write(`${JSON.stringify({ engine: engine.url, token: engine.token, store: join(root, "w") })}\n${JSON.stringify({ cmd: "open", place: "reports" })}\n`);
  child.stdin.flush();
  await Bun.sleep(4000);
  child.stdin.write(`${JSON.stringify({ cmd: "quit" })}\n`); child.stdin.flush(); child.stdin.end();
  const text = await new Response(child.stdout).text();
  console.log("     without X11:", /"ev":"open-failed"[^\n]*/.exec(text)?.[0] ?? /"ev":"opened"/.exec(text)?.[0] ?? text.slice(0, 300));
}
await engine.stop();
rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
console.log(failures ? `${failures} failed` : "all checks passed");
process.exit(failures ? 1 : 0);
