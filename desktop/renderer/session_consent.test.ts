// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { openSessionWithConsent } from "./session_consent.ts";
import type { ToastOpts } from "./ui.ts";

describe("openSessionWithConsent (P-SESSXFER.1, ADR-0682)", () => {
  test("a local session opens at once", () => {
    const opened: string[] = []; const toasts: ToastOpts[] = [];
    openSessionWithConsent({ id: "a" }, (id) => opened.push(id), (o) => toasts.push(o));
    expect(opened).toEqual(["a"]); expect(toasts).toHaveLength(0);
  });
  test("a damaged or unreadable session does not open and says why", () => {
    for (const [session, why] of [[{ id: "a", damaged: true }, "Holds no readable chat"], [{ id: "b", unreadable: true }, "Can't be read right now"]] as const) {
      const opened: string[] = []; const toasts: ToastOpts[] = [];
      openSessionWithConsent(session, (id) => opened.push(id), (o) => toasts.push(o));
      expect(opened).toEqual([]);
      expect(toasts[0]!.title).toBe("This session can't be opened");
      expect(toasts[0]!.desc).toContain(why);
    }
  });
  test("an imported session waits for Open; Cancel opens nothing", () => {
    const opened: string[] = []; const toasts: ToastOpts[] = [];
    openSessionWithConsent({ id: "b", imported: true }, (id) => opened.push(id), (o) => toasts.push(o));
    expect(opened).toEqual([]);
    expect(toasts[0]!.title).toBe("Open an imported session?");
    expect(toasts[0]!.timeout).toBe(0);
    const [cancel, open] = toasts[0]!.actions!;
    expect(cancel!.label).toBe("Cancel"); cancel!.run?.();
    expect(opened).toEqual([]);
    expect(open!.label).toBe("Open"); open!.run!();
    expect(opened).toEqual(["b"]);
  });
});
