// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { companion, frameAddress, openPlace, turnToShow, typedWork, unsentPrompts } from "./companion.ts";

const control = (hidden = false) => { const c = { hidden, clicks: 0, click() { this.clicks++; } }; return c as typeof c & HTMLElement; };

describe("the window beside the Rust app", () => {
  test("without the Rust app's web view an address is as it always was", () => {
    expect(companion()).toBeNull();
    expect(frameAddress("/api/preview/serve?path=a", "tok en", null)).toBe("/api/preview/serve?path=a&t=tok%20en");
    expect(frameAddress("/api/preview/serve?path=a", "", null)).toBe("/api/preview/serve?path=a");
  });

  test("beside the Rust app an address carries a ticket and never the token", () => {
    const asked: string[] = [];
    const c = { openAt: "world", on: () => {}, frameTicket: (a: string) => { asked.push(a); return "abc"; } };
    expect(frameAddress("/api/kgw/asset?id=1", "token", c)).toBe("/api/kgw/asset?id=1&k=abc");
    expect(asked).toEqual(["/api/kgw/asset?id=1"]);
  });

  test("a place is opened with its own controls, in order, once they show", async () => {
    const rail = control(true), tab = control(), found: Record<string, HTMLElement> = { "#railStudio": rail };
    let waited = 0;
    const pause = async (): Promise<void> => { if (++waited === 3) { rail.hidden = false; found['[data-studio-tab="design"]'] = tab; } };
    expect(await openPlace("design", (s) => found[s] ?? null, pause)).toBe(true);
    expect([rail.clicks, tab.clicks, waited]).toEqual([1, 1, 3]);
  });

  test("a place with a rest goes to its opener, and its name alone to its control", async () => {
    const asked: string[] = [], button = control(), pause = async (): Promise<void> => {};
    const direct = { settings: (sec: string) => { asked.push(sec); }, tour: () => { asked.push("tour"); } };
    for (const place of ["settings/voice", "settings", "tour", "settings/a/b"]) expect(await openPlace(place, () => button, pause, direct)).toBe(true);
    expect([asked, button.clicks]).toEqual([["voice", "tour", "a/b"], 1]);
    expect(await openPlace("toString/x", () => null, pause, direct)).toBe(false);
  });

  test("only text the user typed into a form counts as work", () => {
    const field = (value: string, defaultValue = "", other = false) => ({ value, defaultValue, matches: () => other }) as unknown as HTMLInputElement;
    const shown = (): boolean => true;
    expect(typedWork([field("a", "a"), field(" "), field("search", "", true)], shown)).toBe("");
    expect(typedWork([field("x")], () => false)).toBe("");
    const preview = { ...field("http://localhost:47100"), matches: (sel: string) => sel.split(", ").includes("#prevPath") } as HTMLInputElement;
    expect(typedWork([preview], shown)).toBe(""); // the app fills the preview's address itself
    expect(typedWork([field("a", "a"), field("x")], shown)).toContain("not saved");
  });

  test("prompts that wait go with the window; one that went into the turn, or to an agent of its own, stays", () => {
    const picture = { id: "a", dataUrl: "data:image/png;base64,AAAA", mimeType: "image/png", name: "shot.png", bytes: 3 };
    const wait = { text: "then this", mode: "hold" as const, atts: [picture] }, pushed = { text: "note", mode: "push" as const }, away = { text: "elsewhere", mode: "hold" as const };
    const file = { id: "f1", name: "a.pdf" };
    expect(unsentPrompts([pushed, wait, away], (q) => (q === wait ? [file] : []), (q) => q === away, false, [])).toEqual([
      { text: "then this", pictures: [{ dataUrl: picture.dataUrl, name: "shot.png" }], files: [file] },
    ]);
  });

  test("prompts that wait for a Fleet agent's turn do not go to Main", () => {
    expect(unsentPrompts([{ text: "for the agent", mode: "hold" as const }], () => [], () => false, true, [])).toEqual([]);
  });

  test("with the message box on a Fleet agent, the prompts kept for Main go with the window and the agent's stay", () => {
    const main = { text: "for Main", mode: "hold" as const }, note = { text: "pushed on Main", mode: "push" as const }, lane = { text: "for the agent", mode: "hold" as const };
    const file = { id: "f2", name: "b.pdf" };
    expect(unsentPrompts([lane], (q) => (q === main ? [file] : []), () => false, true, [note, main])).toEqual([{ text: "for Main", pictures: [], files: [file] }]);
    expect(unsentPrompts([main], () => [], () => false, false, [lane])).toEqual([{ text: "for Main", pictures: [], files: [] }]);
  });

  test("a turn that ended before this window asked is shown once; what ended before it opened is not", () => {
    const ended = { turnId: "t2", running: false }, runs = { turnId: "t3", running: true };
    expect(turnToShow(null, undefined)).toBeNull();
    expect(turnToShow(ended, undefined)).toBeNull(); // the first look: it is in the session this window loaded
    expect(turnToShow(ended, null)).toBe("show"); // there was none at the first look
    expect(turnToShow(ended, "t1")).toBe("show");
    expect(turnToShow(ended, "t2")).toBeNull();
    expect(turnToShow(runs, "t2")).toBe("follow");
    expect(turnToShow(runs, undefined)).toBe("follow");
  });

  test("an unknown or absent place opens nothing", async () => {
    expect(await openPlace("constructor", () => control(), async () => {})).toBe(false);
    expect(await openPlace("world", () => null, async () => {})).toBe(false);
  });
});
