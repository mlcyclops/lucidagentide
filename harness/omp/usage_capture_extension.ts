// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/usage_capture_extension.ts - P-USAGE.1 (ADR-0790): forward the rate-limit headers of every
// provider response to the desktop's usage meter.
//
// WHY AN EXTENSION. The real per-account usage (Anthropic's subscription 5-hour and 7-day utilization, Codex's
// primary and secondary windows, API-key request and token buckets) rides the response headers of the calls the
// user's turns already make. Only omp sees those responses. omp's extension API fires `after_provider_response`
// with the status and the lowercase headers before the stream body is read, so this hook is the seam: no omp
// fork (invariant 1) and no extra network request.
//
// WHAT IT SENDS. `{ provider, model, status, headers }` where `provider` and `model` come from the omp model that
// produced the response and `headers` holds ONLY the rate-limit headers (desktop/usage_meter.ts
// USAGE_HEADER_PREFIXES). Authorization, cookies, request ids and every other header never leave omp. Responses
// that carry no rate-limit header send nothing.
//
// FAIL-SOFT, like stream_beat_extension.ts. Unset LUCID_USAGE_REPORT_URL (omp not launched by the desktop), a
// missing hook API or a failed POST means the meter shows nothing new, never a broken omp launch. The POST is
// fire-and-forget: omp awaits response hooks before it reads the stream, so waiting on the desktop here would
// slow every model call.

import { pickUsageHeaders } from "../../desktop/usage_meter.ts";
import { engineFetch } from "./engine_channel.ts";

export interface UsageCapture { provider: string; model: string | null; status: number | null; headers: Record<string, string> }

interface OmpHookApi {
  on?: (event: "after_provider_response", handler: (event: unknown, ctx: unknown) => void) => void;
}

/** What to forward for one `after_provider_response`, or null when there is nothing to forward (no rate-limit
 *  header, or no model to name the provider). Pure. */
export function usageCapture(event: unknown, ctx: unknown): UsageCapture | null {
  if (!event || typeof event !== "object" || !("headers" in event)) return null;
  const headers = pickUsageHeaders(event.headers);
  if (!Object.keys(headers).length) return null;
  let model: unknown = null;
  try { model = ctx && typeof ctx === "object" && "model" in ctx ? ctx.model : null; } catch { return null; }
  if (!model || typeof model !== "object" || !("provider" in model) || typeof model.provider !== "string" || !model.provider.trim()) return null;
  const id = "id" in model && typeof model.id === "string" && model.id.trim() ? model.id.trim() : null;
  const status = "status" in event && typeof event.status === "number" ? event.status : null;
  return { provider: model.provider.trim(), model: id, status, headers };
}

export default function usageCaptureExtension(pi: unknown): void {
  try {
    const api = (pi ?? {}) as OmpHookApi;
    if (typeof api.on !== "function") return;
    const url = (process.env.LUCID_USAGE_REPORT_URL ?? "").trim();
    if (!url) return; // not launched by the desktop: nobody shows the meter
    api.on("after_provider_response", (event, ctx) => {
      const capture = usageCapture(event, ctx);
      if (!capture) return;
      void engineFetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(capture) })
        .catch(() => { /* the meter keeps its last reading */ });
    });
  } catch {
    /* A usage readout must never break omp launch. */
  }
}
