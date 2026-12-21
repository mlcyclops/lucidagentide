// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/usage_capture_extension.test.ts - P-USAGE.1 (ADR-0790): what the capture forwards from omp's
// after_provider_response (only rate-limit headers, named by the model's provider), and that the installed hook
// really POSTs it to the desktop and records it there.

import { afterEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { UsageMeterStore } from "../../desktop/usage_meter.ts";
import usageCaptureExtension, { usageCapture } from "./usage_capture_extension.ts";

const fixtures = JSON.parse(readFileSync(join(import.meta.dir, "..", "..", "desktop", "scripts", "fixtures", "usage_headers.json"), "utf8")) as {
  recordedAt: number; responses: Record<string, { provider: string; model: string; status: number; headers: Record<string, string> }>;
};
const sub = fixtures.responses.anthropic_subscription_warn!;
const event = (r: typeof sub) => ({ type: "after_provider_response", status: r.status, headers: r.headers, requestId: "req_1" });
const ctx = (provider: unknown, id: unknown = "claude-sonnet-4-5") => ({ model: { provider, id } });

describe("usageCapture", () => {
  test("forwards only rate-limit headers, with the provider and model omp used", () => {
    const c = usageCapture(event(sub), ctx("anthropic"))!;
    expect(c.provider).toBe("anthropic");
    expect(c.model).toBe("claude-sonnet-4-5");
    expect(c.status).toBe(200);
    expect(Object.keys(c.headers).every((k) => k.startsWith("anthropic-ratelimit-"))).toBe(true);
    expect(c.headers["anthropic-ratelimit-unified-5h-utilization"]).toBe("0.82");
    expect(c.headers).not.toHaveProperty("request-id");
    expect(c.headers).not.toHaveProperty("anthropic-organization-id");
  });

  test("nothing to forward: no rate-limit header, no model, or a model without a provider", () => {
    expect(usageCapture(event(fixtures.responses.no_rate_limit_headers!), ctx("google"))).toBeNull();
    expect(usageCapture(event(sub), {})).toBeNull();
    expect(usageCapture(event(sub), ctx(""))).toBeNull();
    expect(usageCapture(event(sub), ctx(undefined))).toBeNull();
    expect(usageCapture(null, ctx("anthropic"))).toBeNull();
    expect(usageCapture(event(sub), { get model() { throw new Error("mid-switch"); } })).toBeNull();
  });
});

describe("the installed hook", () => {
  const saved = { url: process.env.LUCID_USAGE_REPORT_URL, channel: process.env.LUCID_LANE_CHANNEL };
  afterEach(() => {
    if (saved.url === undefined) delete process.env.LUCID_USAGE_REPORT_URL; else process.env.LUCID_USAGE_REPORT_URL = saved.url;
    if (saved.channel === undefined) delete process.env.LUCID_LANE_CHANNEL; else process.env.LUCID_LANE_CHANNEL = saved.channel;
  });

  test("registers nothing when the desktop gave no report URL", () => {
    delete process.env.LUCID_USAGE_REPORT_URL;
    const events: string[] = [];
    usageCaptureExtension({ on: (e: string) => { events.push(e); } });
    expect(events).toEqual([]);
    expect(() => usageCaptureExtension(null)).not.toThrow();
  });

  test("POSTs each response's capture to the engine, which records it", async () => {
    const store = new UsageMeterStore();
    const bodies: unknown[] = [];
    const { promise: arrived, resolve: got } = Promise.withResolvers<void>();
    const server = Bun.serve({
      port: 0,
      async fetch(req) {
        const b = await req.json();
        bodies.push(b);
        const recorded = store.record(b, fixtures.recordedAt);
        got();
        return Response.json({ ok: true, data: { recorded } });
      },
    });
    try {
      delete process.env.LUCID_LANE_CHANNEL;
      process.env.LUCID_USAGE_REPORT_URL = `http://127.0.0.1:${server.port}/api/usage/limits/report?t=x`;
      const hook: { on?: (e: unknown, c: unknown) => void } = {};
      usageCaptureExtension({ on: (e: string, h: (e: unknown, c: unknown) => void) => { if (e === "after_provider_response") hook.on = h; } });
      expect(hook.on).toBeDefined();
      hook.on!(event(fixtures.responses.no_rate_limit_headers!), ctx("google")); // sends nothing
      hook.on!(event(sub), ctx("anthropic"));
      await arrived;
      expect(bodies).toHaveLength(1);
      expect(JSON.stringify(bodies[0])).not.toContain("req_011CVxQ8b5kXc3m1HqUe9A2r");
      const v = store.view(fixtures.recordedAt);
      expect(v.providers.map((p) => [p.key, p.peak?.percent])).toEqual([["anthropic|subscription", 82]]);
      expect(v.level).toBe("warn");
    } finally {
      server.stop(true);
    }
  });
});
