// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/oauth_failure.ts - remember WHY an OAuth login died after the browser said "success".
//
// The broker (`omp auth-broker login <id>`) serves the local callback page, so the browser shows
// "Authentication Successful" the instant the code lands - but the token exchange and any
// provider-side onboarding (e.g. Google's Code Assist project discovery) run AFTER that page renders.
// When one of those throws, the broker exits without persisting a
// credential, the Settings badge stays "not set", and until now the error text drained from the
// broker's pipes was simply dropped. This module keeps the LAST failure per oauthId so
// /api/auth can surface it: the poller stops spinning and the user sees the actual reason
// (e.g. Google's "requires setting the GOOGLE_CLOUD_PROJECT" abort, which only a Workspace or
// Enterprise account hits; oauthFailureHint turns it into the right next step).
//
// In-memory only, single dev-server process; a restart clears it, which is fine - the record only
// exists to explain the most recent attempt.

export interface OauthFailure { message: string; at: number }

/** Issue #722: what to do after a sign-in failed because Google wants a Cloud project. Only Workspace and
 *  Enterprise accounts are ever asked for one, so personal AI Pro / Ultra accounts are pointed at the
 *  Antigravity card (no project needed) and Workspace / Enterprise accounts at the Gemini Enterprise card. */
const PROJECT_REQUIRED_HINT = "Google asked for a Cloud project, which only Workspace and Enterprise accounts need. A personal Google AI Pro / Ultra account signs in with the \u201cGoogle \u00b7 Antigravity (AI Pro / Ultra)\u201d card and needs no Cloud project. A Workspace or Enterprise account uses the \u201cGoogle Cloud \u00b7 Gemini Enterprise\u201d card.";

/** A short next-step sentence for a recorded failure `message`, or "" when there is nothing more to add. */
export function oauthFailureHint(message: string): string {
  return /GOOGLE_CLOUD_PROJECT|Cloud project/i.test(message) ? PROJECT_REQUIRED_HINT : "";
}

const failures = new Map<string, OauthFailure>();

// eslint-disable-next-line no-control-regex
const ANSI_RE = /\u001b\[[0-9;]*m/g;
const ERRORISH_RE = /error|fail(?:ed|ure)?|requires|denied|forbidden|invalid|expired|cancell?ed|timed? ?out|exception|unauthorized|not authorized|quota/i;
/** One field of Bun's printed error object (`kind: "validation",`, `status: undefined,`) or its stack (`at fn (...)`). */
const ERROR_PROP_RE = /^(?:[A-Za-z_$][\w$]*: (?:"[^"]*"|undefined|null|true|false|-?\d+),?|at \S.*)$/;

/** Pick the most meaningful failure text out of a broker's drained stdout/stderr.
 *  stderr is preferred (that's where the CLI prints its terminal error); within a stream the LAST
 *  error-looking line wins (progress lines precede the throw). Falls back to the last non-empty
 *  line so a novel failure shape still surfaces something. Returns "" only when both streams are
 *  effectively empty. Output is ANSI-stripped and capped so a stack dump can't flood a toast. */
export function extractOauthFailure(out: string, err: string, cap = 500): string {
  const errLines = err.replace(ANSI_RE, "").split(/\r?\n/).map((l) => l.trim()).filter((l) => l.length > 0);
  const outLines = out.replace(ANSI_RE, "").split(/\r?\n/).map((l) => l.trim()).filter((l) => l.length > 0);
  const pick = (ls: string[]) => {
    for (let i = ls.length - 1; i >= 0; i--) {
      const l = ls[i]!;
      if (ERRORISH_RE.test(l)) {
        // A wrapped multi-line error (message + "See https://..." remedy) reads better whole:
        // include the following lines of the same block (they were emitted together), but never Bun's
        // property dump of an error object (`kind: "validation",`), which is noise to a person.
        const block = [l];
        for (const next of ls.slice(i + 1, i + 3)) { if (ERROR_PROP_RE.test(next)) break; block.push(next); }
        return block.join(" ");
      }
    }
    return "";
  };
  const msg = pick(errLines) || pick(outLines) || errLines.at(-1) || outLines.at(-1) || "";
  return msg.length > cap ? msg.slice(0, cap - 1) + "\u2026" : msg;
}

/** Record the failure for `oauthId` (empty message still records a generic one - the login DID fail). */
export function recordOauthFailure(oauthId: string, message: string): OauthFailure {
  const f: OauthFailure = { message: message || "Sign-in did not complete (the login helper exited without saving a credential).", at: Date.now() };
  failures.set(oauthId, f);
  return f;
}

/** Forget the failure for `oauthId` - called when a new attempt starts and when a credential lands. */
export function clearOauthFailure(oauthId: string): void {
  failures.delete(oauthId);
}

export function getOauthFailure(oauthId: string): OauthFailure | undefined {
  return failures.get(oauthId);
}
