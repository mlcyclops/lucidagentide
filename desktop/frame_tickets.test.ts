// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { FrameTickets } from "./frame_tickets.ts";

const K = "0123456789abcdef0123456789abcdef";
const at = (address: string): URL => new URL(address, "http://127.0.0.1:7811");

describe("frame tickets", () => {
  test("a ticket opens its own address, again too, and no other", async () => {
    const t = new FrameTickets(5);
    expect(t.register(K, "/api/preview/serve?path=%2Fa.html")).toBe(true);
    expect(await t.admits(at(`/api/preview/serve?path=%2Fa.html&k=${K}`))).toBe(true);
    expect(await t.admits(at(`/api/preview/serve?path=%2Fa.html&k=${K}`))).toBe(true);
    for (const other of [`/api/preview/serve?path=%2Fb.html&k=${K}`, `/api/vault/list?path=%2Fa.html&k=${K}`, `/api/preview/serve?path=%2Fa.html&k=${K}&path=%2Fb.html`, `/api/preview/serve?k=${K}&path=%2Fa.html`, "/api/preview/serve?path=%2Fa.html", `/api/preview/serve?path=%2Fa.html&k=${K.replace("0", "1")}`]) {
      expect(await t.admits(at(other))).toBe(false);
    }
  });

  test("an address the browser escapes further is still its own", async () => {
    const t = new FrameTickets(5), address = "/api/preview/serve?path=" + encodeURIComponent("/it's (a) file.html");
    t.register(K, address);
    expect(await t.admits(at(`${address}&k=${K}`))).toBe(true);
  });

  test("a request that comes before its registration waits for it, and not for ever", async () => {
    const t = new FrameTickets(200);
    const early = t.admits(at(`/api/kgw/asset?id=1&k=${K}`));
    t.register(K, "/api/kgw/asset?id=1");
    expect(await early).toBe(true);
    expect(await new FrameTickets(5).admits(at(`/api/kgw/asset?id=1&k=${K}`))).toBe(false);
  });

  test("a ticket cannot be moved to another address, and only a random one is taken", () => {
    const t = new FrameTickets(5);
    expect(t.register(K, "/api/kgw/asset?id=1")).toBe(true);
    expect(t.register(K, "/api/kgw/asset?id=2")).toBe(false);
    for (const bad of ["", "k", K.toUpperCase(), `${K}0`, 7, null]) expect(t.register(bad, "/api/kgw/asset?id=1")).toBe(false);
    for (const bad of ["", "http://example.com/api/", "/app.js", "/api/vault/list", "/api/preview/serve/../../vault/list", "/api/" + "x".repeat(9000), 7]) expect(t.register("f".repeat(32), bad)).toBe(false);
  });

  test("the oldest ticket goes when there are too many", async () => {
    const t = new FrameTickets(5);
    const id = (n: number): string => n.toString(16).padStart(32, "0");
    for (let n = 0; n <= 256; n++) t.register(id(n), `/api/kgw/asset?id=${n}`);
    expect(await t.admits(at(`/api/kgw/asset?id=0&k=${id(0)}`))).toBe(false);
    expect(await t.admits(at(`/api/kgw/asset?id=256&k=${id(256)}`))).toBe(true);
  });
});
