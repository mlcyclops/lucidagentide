// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-FLEET.L21 (ADR-0846): a token typed in a clone form belongs to the https host that was in the address field
// when it was typed. The forms keep it while the address stays on that host (host means host and port, lower
// case) and clear it, with one line saying so, when the address moves to another host or to no https host.
// Submit runs the same check and sends the host the token was typed for, which is also where Remember stores it.

import { describe, expect, test } from "bun:test";

type TokenState = { token: string; host: string | null };
type Mod = {
  tokenHost: (address: string) => string | null;
  onTokenTyped: (state: TokenState, token: string, address: string) => TokenState;
  onAddressChanged: (state: TokenState, address: string) => { state: TokenState; note: string };
  tokenForSubmit: (state: TokenState, address: string) => { pat?: string; patHost?: string; note: string };
};

// Loaded at run time so a missing module reports as a failed assertion in each test, not one load error.
const mod = (await import("./clone_token_host.ts").catch(() => null)) as Mod | null;
const m = (): Mod => {
  expect(mod).not.toBeNull();
  return mod!;
};
const EMPTY: TokenState = { token: "", host: null };
const typed = (address: string, token = "tok1"): TokenState => m().onTokenTyped(EMPTY, token, address);

describe("tokenHost", () => {
  test("is the https host and port, lower case", () => {
    expect(m().tokenHost("https://Example.COM/acme/widget.git")).toBe("example.com");
    expect(m().tokenHost("https://example.com:8443/acme/widget")).toBe("example.com:8443");
  });
  test("is null for an ssh address or no address", () => {
    expect(m().tokenHost("git@example.com:acme/widget.git")).toBeNull();
    expect(m().tokenHost("ssh://git@example.com/acme/widget.git")).toBeNull();
    expect(m().tokenHost("")).toBeNull();
  });
});

describe("typing a token", () => {
  test("binds it to the https host in the address field", () => {
    expect(typed("https://example.com/acme/widget")).toEqual({ token: "tok1", host: "example.com" });
  });
  test("with no https host known it stays unbound, then binds to the first https host that appears", () => {
    const s = typed("");
    expect(s.host).toBeNull();
    const a = m().onAddressChanged(s, "https://example.org/acme/widget");
    expect(a.state).toEqual({ token: "tok1", host: "example.org" });
    expect(a.note).toBe("");
    const b = m().onAddressChanged(a.state, "https://example.com/acme/widget");
    expect(b.state.token).toBe("");
    expect(b.note).toBe("Token cleared: it was typed for example.org.");
  });
});

describe("changing the address", () => {
  test("on the same host (path, case, .git) keeps the token", () => {
    let s = typed("https://example.com/acme/widget");
    for (const addr of ["https://example.com/acme/other", "https://EXAMPLE.com/acme/other.git", "https://example.com/team/sub/repo"]) {
      const r = m().onAddressChanged(s, addr);
      expect(r.state).toEqual({ token: "tok1", host: "example.com" });
      expect(r.note).toBe("");
      s = r.state;
    }
  });
  test("to another host clears the token and says which host it was typed for", () => {
    const r = m().onAddressChanged(typed("https://example.com/acme/widget"), "https://example.org/acme/widget");
    expect(r.state.token).toBe("");
    expect(r.note).toBe("Token cleared: it was typed for example.com.");
  });
  test("to another port on the same name counts as another host", () => {
    const r = m().onAddressChanged(typed("https://example.com/acme/widget"), "https://example.com:8443/acme/widget");
    expect(r.state.token).toBe("");
    expect(r.note).toBe("Token cleared: it was typed for example.com.");
  });
  test("to an ssh address clears the token", () => {
    const r = m().onAddressChanged(typed("https://example.com/acme/widget"), "git@example.com:acme/widget.git");
    expect(r.state.token).toBe("");
    expect(r.note).toBe("Token cleared: it was typed for example.com.");
  });
  test("to no address clears the token", () => {
    const r = m().onAddressChanged(typed("https://example.com/acme/widget"), "");
    expect(r.state.token).toBe("");
    expect(r.note).toBe("Token cleared: it was typed for example.com.");
  });
});

describe("submit", () => {
  test("sends the token with the host it was typed for", () => {
    const r = m().tokenForSubmit(typed("https://example.com/acme/widget"), "https://example.com/acme/widget.git");
    expect(r).toEqual({ pat: "tok1", patHost: "example.com", note: "" });
  });
  test("an address pasted and sent in one step on another host sends no token", () => {
    const r = m().tokenForSubmit(typed("https://example.com/acme/widget"), "https://example.org/acme/widget");
    expect(r.pat).toBeUndefined();
    expect(r.patHost).toBeUndefined();
    expect(r.note).toBe("Token cleared: it was typed for example.com.");
  });
  test("an ssh address never sends a token", () => {
    const r = m().tokenForSubmit(typed("https://example.com/acme/widget"), "git@example.com:acme/widget.git");
    expect(r.pat).toBeUndefined();
    expect(r.patHost).toBeUndefined();
  });
  test("a token typed before any address binds to the address it is sent with", () => {
    const r = m().tokenForSubmit(typed(""), "https://example.com/acme/widget");
    expect(r).toEqual({ pat: "tok1", patHost: "example.com", note: "" });
  });
  test("no token sends nothing", () => {
    const r = m().tokenForSubmit(EMPTY, "https://example.com/acme/widget");
    expect(r.pat).toBeUndefined();
    expect(r.patHost).toBeUndefined();
  });
});
