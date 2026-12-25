// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-FLEET.L21 (ADR-0846): the token field binds to the host in the address field for http as for https, and
// an http address never sends a token: the form says so. Typing into the field after the address moved to
// another host starts over instead of moving the token.

import { describe, expect, test } from "bun:test";
import { onAddressChanged, onTokenTyped, tokenForSubmit, type TokenState } from "./clone_token_host.ts";

const EMPTY: TokenState = { token: "", host: null };

describe("an http address", () => {
  test("binds the token to its host, and another host clears it", () => {
    const s = onTokenTyped(EMPTY, "tok1", "http://example.org/acme/widget");
    expect(s).toEqual({ token: "tok1", host: "example.org" });
    const r = onAddressChanged(s, "https://example.com/acme/widget");
    expect(r.state.token).toBe("");
    expect(r.note).toBe("Token cleared: it was typed for example.org.");
  });
  test("never sends a token and says so", () => {
    const r = tokenForSubmit(onTokenTyped(EMPTY, "tok1", "http://example.org/acme/widget"), "http://example.org/acme/widget");
    expect(r.pat).toBeUndefined();
    expect(r.patHost).toBeUndefined();
    expect(r.note).not.toBe("");
  });
  test("the same host over https keeps the token", () => {
    const s = onTokenTyped(EMPTY, "tok1", "http://example.org/acme/widget");
    expect(tokenForSubmit(s, "https://example.org/acme/widget")).toEqual({ pat: "tok1", patHost: "example.org", note: "" });
  });
});

describe("typing after the address moved without notice", () => {
  test("clears the token instead of moving it", () => {
    const s = onTokenTyped(EMPTY, "tok1", "https://example.com/acme/widget");
    expect(onTokenTyped(s, "tok12", "https://example.org/acme/widget")).toEqual({ token: "", host: null });
  });
  test("an emptied field forgets its host", () => {
    const s = onTokenTyped(onTokenTyped(EMPTY, "tok1", "https://example.com/acme/widget"), "", "https://example.com/acme/widget");
    expect(s.host).toBeNull();
    expect(onTokenTyped(s, "t", "https://example.org/acme/widget")).toEqual({ token: "t", host: "example.org" });
  });
});

describe("token first, then the address typed letter by letter", () => {
  test("keeps the token and binds it to the whole host", () => {
    const addr = "https://example.org/acme/widget";
    let s = onTokenTyped(EMPTY, "tok1", "");
    for (let i = 1; i <= addr.length; i++) {
      const r = onAddressChanged(s, addr.slice(0, i));
      expect(r.note).toBe("");
      s = r.state;
    }
    expect(s).toEqual({ token: "tok1", host: "example.org" });
  });
  test("a bound token stays while the host is retyped, and goes when another host is complete", () => {
    let s = onTokenTyped(EMPTY, "tok1", "https://example.org/acme/widget");
    for (const a of ["https://example.org/acme/widge", "https://example.or", "https://exa", "https://example.com"]) {
      const r = onAddressChanged(s, a);
      expect(r.note).toBe("");
      s = r.state;
    }
    const r = onAddressChanged(s, "https://example.com/a");
    expect(r.state.token).toBe("");
    expect(r.note).toBe("Token cleared: it was typed for example.org.");
  });
});

describe("a token typed beside a bare host", () => {
  test("binds to that host, and a longer host typed later clears it", () => {
    const s = onTokenTyped(EMPTY, "tok1", "https://example.co");
    expect(s).toEqual({ token: "tok1", host: "example.co" });
    const r = onAddressChanged(s, "https://example.com/acme/widget");
    expect(r.state.token).toBe("");
    expect(r.note).toBe("Token cleared: it was typed for example.co.");
  });
});
