// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Proves the old side's dumper and the comparison together: a page with a known 6 px shift and a known colour step
// must be reported, the same page twice must not. (The Rust dumper has its own test in tests/visual_compare.rs.)
import { createRequire } from "node:module";
import { rmSync } from "node:fs";
import { join } from "node:path";
import { compare } from "./compare.ts";
import { dumpPage } from "./old.ts";
import type { Dump, Measured } from "./types.ts";

const page = (left: number, background: string) =>
  `<style>body{margin:0;background:#101010;font:14px/20px Inter,sans-serif;color:#eee}
button{position:absolute;left:${left}px;top:40px;width:120px;height:32px;border:0;border-radius:8px;background:${background};color:#fff;font:inherit}</style><button>Send</button>`;

export async function selftest(repo: string, chromium: string, work: string): Promise<number> {
  const puppeteer = createRequire(join(repo, "package.json"))("puppeteer-core");
  const browser = await puppeteer.launch({ executablePath: chromium, headless: "shell", userDataDir: join(work, "profile") });
  try {
    const tab = await browser.newPage();
    const dump = async (html: string): Promise<Dump> => {
      await tab.setContent(html);
      const elements = (await tab.evaluate(dumpPage, [{ name: "send", old: { css: "button" } }])) as Record<string, Measured | null>;
      return { side: "old", screen: "selftest", theme: "lucid-dark", width: 800, height: 600, elements, problems: [] };
    };
    const base = await dump(page(20, "#3060c0"));
    const same = compare(base, await dump(page(20, "#3060c0")));
    const moved = compare(base, await dump(page(26, "#4878d8"))).map((d) => d.what.replace(/ \(.*/, ""));
    const ok = same.length === 0 && moved.join() === "x,background";
    console.log(`identical: ${same.length} differences; 6 px shift and colour step: ${moved.join(", ")}`);
    console.log(ok ? "selftest passed" : "selftest FAILED");
    return ok ? 0 : 1;
  } finally {
    await browser.close();
    rmSync(work, { recursive: true, force: true });
  }
}
