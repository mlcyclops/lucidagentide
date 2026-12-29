// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-ENDPOINT.1 (ADR-0789): a held lane's calls back follow the engine that holds it to whatever port it bound.
// Real loopback servers stand in for the engines (the channel gate and the signed reply exactly as dev.ts runs them),
// so a call that goes to the dead engine's port fails for real instead of hitting a mock.

import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CHANNEL_ENV, ChannelProofError, engineFetch, mintChannelKey } from "../harness/omp/engine_channel.ts";
import { ENDPOINT_ENV, namesAnotherEngine, readEnginePort, retargetToEngine, writeEngineEndpoint } from "../harness/omp/engine_endpoint.ts";
import { pidAlive } from "./engine_discovery.ts";
import { answerChannel, LaneChannels } from "./lane_channel.ts";
import { HolderPool } from "./lane_holder.ts";

const cleanup: (() => void)[] = [];
afterEach(() => { while (cleanup.length) cleanup.pop()!(); });

function tempDir(): string {
  const d = mkdtempSync(join(tmpdir(), "lucid-endpoint-"));
  cleanup.push(() => rmSync(d, { recursive: true, force: true }));
  return d;
}

/** An engine on a fresh loopback port that holds `laneId` under `key` and answers its interject drain with `tag`. */
function engine(laneId: string, key: string, tag: string): number {
  const channels = new LaneChannels();
  channels.register(laneId, key);
  const srv = Bun.serve({
    port: 0, hostname: "127.0.0.1",
    async fetch(req) {
      const ch = await channels.authenticate(req, new URL(req.url));
      if (!ch) return new Response("forbidden", { status: 403 });
      return answerChannel(ch, Response.json({ ok: true, data: { notes: [tag], peer: [] } }));
    },
  });
  cleanup.push(() => srv.stop(true));
  return srv.port!;
}

/** A loopback port nothing listens on any more: the engine that started the lane, gone. */
function deadPort(): number {
  const srv = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response("") });
  const port = srv.port!;
  srv.stop(true);
  return port;
}

const drain = async (port: number, env: Record<string, string | undefined>): Promise<unknown> =>
  (await engineFetch(`http://127.0.0.1:${port}/api/interject/pending?t=dead-engine-token&target=lane-a`, { signal: AbortSignal.timeout(3000) }, env)).json();

describe("a held lane after its engine came back on another port", () => {
  test("its call to the dead engine's port reaches the engine the endpoint file names", async () => {
    const key = mintChannelKey();
    const pool = new HolderPool(tempDir(), "lucid-holder-not-run");
    const launchedOn = deadPort();
    const now = engine("lane-a", key, "from the new engine");
    pool.publishEndpoint(now);
    expect(await drain(launchedOn, { [CHANNEL_ENV]: key, [ENDPOINT_ENV]: pool.endpointFile })).toEqual({ ok: true, data: { notes: ["from the new engine"], peer: [] } });
  });

  test("the file is read on every call: a second restart is followed too", async () => {
    const key = mintChannelKey();
    const pool = new HolderPool(tempDir(), "lucid-holder-not-run");
    const env = { [CHANNEL_ENV]: key, [ENDPOINT_ENV]: pool.endpointFile };
    const launchedOn = deadPort();
    pool.publishEndpoint(engine("lane-a", key, "engine B"));
    expect(await drain(launchedOn, env)).toEqual({ ok: true, data: { notes: ["engine B"], peer: [] } });
    pool.publishEndpoint(engine("lane-a", key, "engine C"));
    expect(await drain(launchedOn, env)).toEqual({ ok: true, data: { notes: ["engine C"], peer: [] } });
  });

  test("a port in the file whose engine does not hold the lane gets no trusted answer", async () => {
    const key = mintChannelKey();
    const pool = new HolderPool(tempDir(), "lucid-holder-not-run");
    pool.publishEndpoint(engine("lane-other", mintChannelKey(), "not yours")); // answers 403, unsigned
    await expect(drain(deadPort(), { [CHANNEL_ENV]: key, [ENDPOINT_ENV]: pool.endpointFile })).rejects.toBeInstanceOf(ChannelProofError);
  });

  test("no endpoint file, or a torn one: the lane calls the port it was launched with", async () => {
    const key = mintChannelKey();
    const dir = tempDir();
    const launchedOn = engine("lane-a", key, "the launching engine");
    const missing = join(dir, "engine-endpoint.json");
    expect(await drain(launchedOn, { [CHANNEL_ENV]: key, [ENDPOINT_ENV]: missing })).toEqual({ ok: true, data: { notes: ["the launching engine"], peer: [] } });
    writeFileSync(missing, "{\"v\":1,\"po");
    expect(await drain(launchedOn, { [CHANNEL_ENV]: key, [ENDPOINT_ENV]: missing })).toEqual({ ok: true, data: { notes: ["the launching engine"], peer: [] } });
  });

  test("a lane with no channel key (the engine's own child) is never moved", async () => {
    const pool = new HolderPool(tempDir(), "lucid-holder-not-run");
    const own = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: (req) => new Response(new URL(req.url).searchParams.get("t") ?? "") });
    cleanup.push(() => own.stop(true));
    pool.publishEndpoint(deadPort());
    const res = await engineFetch(`http://127.0.0.1:${own.port}/api/interject/pending?t=live-token`, {}, { [ENDPOINT_ENV]: pool.endpointFile });
    expect(await res.text()).toBe("live-token");
  });
});

describe("the endpoint file", () => {
  test("is written whole, owner-only, with no temp file left; anything off-shape reads as no port", () => {
    const dir = tempDir();
    const path = join(dir, "engine-endpoint.json");
    writeEngineEndpoint(path, 53190, 4242);
    expect(readEnginePort(path)).toBe(53190);
    expect(readdirSync(dir)).toEqual(["engine-endpoint.json"]);
    if (process.platform !== "win32") expect(statSync(path).mode & 0o777).toBe(0o600);
    writeEngineEndpoint(path, 5319);
    expect(readEnginePort(path)).toBe(5319);
    expect(() => writeEngineEndpoint(path, 70000)).toThrow(RangeError);
    expect(readdirSync(dir)).toEqual([]); // a failed publish leaves no stale port (or temp file) behind (review of #868)
    writeEngineEndpoint(path, 5319);
    for (const bad of ["", "[]", "null", "{\"v\":2,\"port\":5319}", "{\"v\":1,\"port\":0}", "{\"v\":1,\"port\":\"5319\"}", "{\"v\":1,\"port\":5319.5}"]) {
      writeFileSync(path, bad);
      expect(readEnginePort(path)).toBeNull();
    }
    expect(readEnginePort(undefined)).toBeNull();
    expect(readEnginePort(join(dir, "absent.json"))).toBeNull();
  });

  test("a write that fails on disk removes the previous engine's file, so held lanes fall back to their launch port", () => {
    const dir = tempDir();
    const path = join(dir, "engine-endpoint.json");
    writeEngineEndpoint(path, 53190, 4242);
    mkdirSync(`${path}.777.tmp`); // the temp file cannot be written: a directory holds its name
    expect(() => writeEngineEndpoint(path, 61234, 777)).toThrow();
    expect(existsSync(path)).toBe(false);
    expect(readEnginePort(path)).toBeNull();
    const url = new URL("http://127.0.0.1:5319/api/x");
    retargetToEngine(url, path);
    expect(url.port).toBe("5319");
  });

  test("moves only the port of a loopback URL", () => {
    const dir = tempDir();
    const path = join(dir, "engine-endpoint.json");
    writeEngineEndpoint(path, 61234);
    const local = new URL("http://127.0.0.1:5319/api/checkout/gate?target=lane-a&command=git%20add");
    retargetToEngine(local, path);
    expect(local.toString()).toBe("http://127.0.0.1:61234/api/checkout/gate?target=lane-a&command=git%20add");
    const remote = new URL("https://example.com:8443/api/x");
    retargetToEngine(remote, path);
    expect(remote.toString()).toBe("https://example.com:8443/api/x");
  });

  test("names another engine only while its pid lives and its port accepts a connection", async () => {
    const path = join(tempDir(), "engine-endpoint.json");
    const srv = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response("") });
    cleanup.push(() => srv.stop(true));
    const ended = Bun.spawn([process.execPath, "-e", ""]);
    await ended.exited;
    const running = Bun.spawn([process.execPath, "-e", "setInterval(() => {}, 1000)"]);
    cleanup.push(() => running.kill());
    const other = running.pid;
    const named = async (port: number, pid: number): Promise<boolean> => {
      writeEngineEndpoint(path, port, pid);
      return namesAnotherEngine(path, pidAlive);
    };
    expect(await named(srv.port!, other)).toBe(true);
    expect(await named(srv.port!, ended.pid)).toBe(false);
    expect(await named(deadPort(), other)).toBe(false);
    expect(await named(srv.port!, process.pid)).toBe(false);
    for (const bad of ["{\"v\":1,\"po", `{"v":1,"port":${srv.port}}`, `{"v":1,"port":${srv.port},"pid":0}`]) {
      writeFileSync(path, bad);
      expect(await namesAnotherEngine(path, pidAlive)).toBe(false);
    }
    rmSync(path);
    expect(await namesAnotherEngine(path, pidAlive)).toBe(false);
  });

  test("lives beside the holder records and is not taken for one", () => {
    const dir = tempDir();
    const pool = new HolderPool(dir, "lucid-holder-not-run");
    pool.publishEndpoint(5319);
    expect(pool.endpointFile).toBe(join(dir, "engine-endpoint.json"));
    expect(pool.all()).toEqual([]);
    expect(pool.runtimesInUse()).toEqual(new Set());
  });
});
