// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/oauth_failure.test.ts - the OAuth "why did the login die" record (oauth_failure.ts).
// The load-bearing case: Google's Gemini CLI flow throws AFTER the browser's "Authentication
// Successful" page (project discovery), so the broker's stderr is the only evidence; extraction
// must find that line, and the record lifecycle must clear on retry/success so a stale reason
// never shadows a working credential.

import { describe, expect, test } from "bun:test";
import { MAJORS } from "./auth_status.ts";
import { clearOauthFailure, extractOauthFailure, getOauthFailure, oauthFailureHint, recordOauthFailure } from "./oauth_failure.ts";

const GEMINI_ABORT =
  "This account requires setting the GOOGLE_CLOUD_PROJECT or GOOGLE_CLOUD_PROJECT_ID environment variable.\n" +
  "See https://goo.gle/gemini-cli-auth-docs#workspace-gca";

describe("extractOauthFailure", () => {
  test("finds the Gemini GOOGLE_CLOUD_PROJECT abort on stderr behind stdout progress noise", () => {
    const out = "Open this URL in your browser:\nhttps://accounts.google.com/o/oauth2/v2/auth?x=1\nExchanging authorization code for tokens...\nChecking for existing Cloud Code Assist project...";
    const err = `Error: ${GEMINI_ABORT}`;
    const msg = extractOauthFailure(out, err);
    expect(msg).toContain("GOOGLE_CLOUD_PROJECT");
    expect(msg).toContain("goo.gle/gemini-cli-auth-docs"); // the remedy line rides along
  });

  test("stderr wins over stdout; the LAST error-looking line wins within a stream", () => {
    const err = "loadCodeAssist failed: 429 rate limited\nonboardUser failed: 403 Forbidden: no license";
    expect(extractOauthFailure("Token exchange failed: earlier", err)).toContain("onboardUser failed: 403");
  });

  test("a Bun-printed error object keeps its message and drops the field dump and stack (seen on a bad Antigravity code)", () => {
    const err = [
      "659 | \t</body>",
      "OAuthError: Antigravity CLI sign-in failed; try signing in again",
      "       kind: \"validation\",",
      "   provider: \"antigravity-cli\",",
      "     status: undefined,",
      "",
      "      at Xwi (cli.js:664:673)",
    ].join("\n");
    expect(extractOauthFailure("", err)).toBe("OAuthError: Antigravity CLI sign-in failed; try signing in again");
  });

  test("no error-looking line: falls back to the last non-empty line, ANSI-stripped", () => {
    expect(extractOauthFailure("progress a\n\u001b[31mfinal line\u001b[0m\n\n", "")).toBe("final line");
  });

  test("empty output extracts empty (record substitutes the generic message)", () => {
    expect(extractOauthFailure("", "")).toBe("");
    expect(recordOauthFailure("t-empty", "").message).toContain("without saving a credential");
    clearOauthFailure("t-empty");
  });

  test("caps runaway output so a stack dump cannot flood a toast", () => {
    const msg = extractOauthFailure("", "Error: " + "x".repeat(2000));
    expect(msg.length).toBeLessThanOrEqual(500);
  });
});

describe("oauthFailureHint (issue #722)", () => {
  const nameOf = (id: string) => MAJORS.find((m) => m.id === id)!.name;

  test("a project-required failure points personal accounts at the Antigravity card and Workspace at Gemini Enterprise", () => {
    const hint = oauthFailureHint(GEMINI_ABORT);
    // The hint quotes the cards by their real names, so a rename of either card fails here.
    expect(hint).toContain(nameOf("antigravity-cli"));
    expect(hint).toContain(nameOf("google-vertex"));
    expect(hint).toMatch(/personal/i);
    expect(hint).toMatch(/Workspace/);
  });

  test("it never tells a personal account to set a project, and says the Antigravity card needs none", () => {
    const hint = oauthFailureHint("Error: This account requires setting the GOOGLE_CLOUD_PROJECT environment variable.");
    expect(hint).not.toContain("GOOGLE_CLOUD_PROJECT");
    expect(hint).not.toMatch(/GCP project ID/i);
    expect(hint).toMatch(/needs no Cloud project/);
  });

  test("other failures get no project hint", () => {
    expect(oauthFailureHint("Token exchange failed: 403 Forbidden")).toBe("");
    expect(oauthFailureHint("")).toBe("");
  });

  test("the copy has no em or en dash and stays plain text", () => {
    const hint = oauthFailureHint(GEMINI_ABORT);
    expect(hint).not.toMatch(/[\u2013\u2014]/);
    expect(hint).not.toContain("\n");
  });
});

describe("failure record lifecycle", () => {
  test("record → get → clear; clearing is what a retry and a success both do", () => {
    expect(getOauthFailure("t-gemini")).toBeUndefined();
    const f = recordOauthFailure("t-gemini", GEMINI_ABORT.replace("\n", " "));
    expect(getOauthFailure("t-gemini")?.message).toContain("GOOGLE_CLOUD_PROJECT");
    expect(f.at).toBeGreaterThan(0);
    clearOauthFailure("t-gemini");
    expect(getOauthFailure("t-gemini")).toBeUndefined();
  });
});
