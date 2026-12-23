// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import * as n from "../../../../../desktop/renderer/net_status.ts";

// Deterministic generator: the fixture must regenerate byte for byte.
let seed = 0xbee7;
const next = (k: number): number => {
  seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
  return (seed >>> 8) % k;
};
const pick = <T>(xs: readonly T[]): T => xs[next(xs.length)]!;

const MS = [0, 1, 40, 80.5, 799, 800, 801, 999.5, 1200, 1249, 1250, 4000, null];
const REASONS = [
  "", "429 overloaded_error", "529 Overloaded", "getaddrinfo ENOTFOUND api.anthropic.com", "enotfound", "xENOTFOUND", "ENOTFOUNDx",
  "read ECONNRESET", "EAI_AGAIN", "ECONNREFUSED 127.0.0.1", "ECONNABORTED", "ETIMEDOUT", "ENETUNREACH", "ENETDOWN", "EHOSTUNREACH",
  "write EPIPE", "pipeline", "UND_ERR_CONNECT_TIMEOUT", "und_err_socket.", "UND_ERR_", "UND_ERR_X1", "UND_ERR_1", "xUND_ERR_SOCKET",
  "socket hang up", "Fetch Failed", "network error", "network is unreachable", "network connection", "network down", "unable to connect",
  "connection reset", "connection was refused", "Connection Closed", "connection lost", "connection was fine", "failed to fetch",
  "TLS handshake", "dns lookup", "DNS", "cdns", "dns_x", "\u00e9dns", "timed out", "Request timeout", "timeouts",
  "acp: initialize timed out after 20000ms", "ACP: Session/New Timed Out", "acp: session/load timed out", "acp: session/resume timed out",
  "acp: session/set_config_option timed out", "acp: session/set_mode timed out", "acp: session/prompt timed out", "x acp: initialize timed out",
  "acp:  initialize timed out", "acp: initialize  timed out", "failed to start", "not started",
];
const MODELS = [
  "", "claude-opus-5", "CLAUDE", "anthropic/x", "fable", "google/gemini-4", "xai/grok-4", "openrouter/meta", "openrouter/anthropic/claude",
  "gpt-6", "openai/x", "codex", "o3", "a/o4-mini", "solo3", "x-o1", "mistral", "asksage-openai/gpt-5", "ASKSAGE/claude", "\u212Aimi-grok",
  "\u0130nstruct-o3", "http://169.254.169.254/latest",
];
const URLS = [
  "https://api.anthropic.com", "https://API.Anthropic.com:443/v1", "http://a.example:80/", "http://a.example:8080/p?q#f", "https://u:p@h.example:9/x",
  "http://[::1]:5319/", "http://127.1/", "https://b\u00fccher.example/", "file:///etc/hosts", "file://localhost/x", "mailto:a@b", "data:text/plain,x",
  "ws://h.example:443", "custom://Host:12/x", "localhost:8080", "not a url", "", "//host/x", "http://", "http://h:99999/",
];
const TONES = [undefined, "warn", "danger", "ok", "WARN", ""];
const TEXTS = ["Push not delivered", "Tool call blocked", "QUARANTINE", "security", "Approval needed", "Access denied", "Policy", "lockdown", "scan", "gateway", "secret", "Credential", "x", ""];

export function cases(): unknown {
  const views: n.NetView[] = [];
  const summaries: string[] = [];
  for (let i = 0; i < 250; i++) {
    const samples = Array.from({ length: next(20) }, (_, at) => {
      const ms = pick(MS);
      return { at, ok: ms !== null && next(4) > 0, ms: next(10) > 0 ? ms : null };
    });
    const target = pick(["", "h", "api.anthropic.com"]);
    const view = n.summarizeNet(samples, target);
    views.push(view);
    summaries.push(JSON.stringify([samples, target, view]));
  }
  const judged = [];
  for (let i = 0; i < 400; i++) {
    const at = next(views.length + 1);
    const view = views[at] ?? null;
    const browserOnline = next(5) > 0;
    const reason = pick(REASONS);
    const cause = pick(["network", "starting", "model"] as const);
    const input = { cause, view, browserOnline, modelsReady: next(2) === 0, waitedMs: pick([0, 14999, 15000, 99999]), attempts: next(3) };
    const toast = { tone: pick(TONES), title: pick(TEXTS), desc: pick(TEXTS) };
    judged.push(JSON.stringify({
      at: view === null ? null : at, browserOnline, reason, cause, modelsReady: input.modelsReady, waitedMs: input.waitedMs, attempts: input.attempts,
      toast: [toast.tone ?? null, toast.title, toast.desc],
      state: n.effectiveState(view, browserOnline),
      label: n.netLabel(view, browserOnline),
      failure: n.classifyTurnFailure({ reason, view, browserOnline }),
      verdict: n.standbyVerdict(input),
      hold: n.shouldHoldToast(toast, view, browserOnline),
    }));
  }
  // Every reason on a healthy and a slow link, so each pattern is exercised where it decides.
  const slow = n.summarizeNet([{ at: 0, ok: true, ms: 900 }, { at: 1, ok: true, ms: 900 }, { at: 2, ok: true, ms: 900 }], "h");
  const healthy = n.summarizeNet([{ at: 0, ok: true, ms: 9 }], "h");
  const readiness = Array.from({ length: 16 }, (_, i) => n.readinessPending({ engine: !!(i & 1), network: !!(i & 2), models: !!(i & 4), settings: !!(i & 8) }));
  const targets = [];
  for (const model of MODELS) {
    for (const opts of [{}, { asksageBase: "https://gov.example" }, { override: "https://proxy.corp", asksageBase: "https://gov.example" }, { override: "", asksageBase: "" }]) {
      targets.push(JSON.stringify([model, opts, n.probeTargetFor(model, opts)]));
    }
  }
  return {
    constants: [n.NET_WINDOW, n.SLOW_MS, n.RECENT, n.UNSTABLE_LOSS, n.STABLE_RUN, n.MAX_AUTO_RESEND, n.STARTUP_GRACE_MS],
    summaries,
    judged,
    reasons: REASONS.map((r) => [r, n.classifyTurnFailure({ reason: r, view: healthy, browserOnline: true }), n.classifyTurnFailure({ reason: r, view: slow, browserOnline: true })]),
    latency: [...MS, -1, 999.4999, 1050, 1150, 1350, 2250, 2750, 12345, 1e7].map((ms) => [ms, n.fmtLatency(ms)]),
    readiness,
    targets,
    hosts: URLS.map((u) => [u, n.hostOf(u)]),
  };
}
