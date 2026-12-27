// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for lucid-api: run `bun native/fixtures/lucid-api/export.ts` from the repo root.
// Writes stream_end.json and origin_guard.json next to this script from the TypeScript originals.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { STREAM_DROPPED_NOTICE, streamEndEvents, TERMINAL_EVENT_TYPES } from "../../../desktop/renderer/stream_end.ts";
import { isAllowedRequest } from "../../../desktop/origin_guard.ts";

const dir = import.meta.dir;
const states = [];
for (const aborted of [false, true]) for (const terminalDone of [false, true]) for (const tail of [undefined, false, true]) {
  const state = { aborted, terminalDone, ...(tail === undefined ? {} : { tail }) };
  states.push({ state, out: streamEndEvents(state) });
}
writeFileSync(join(dir, "stream_end.json"), JSON.stringify({ notice: STREAM_DROPPED_NOTICE, terminal: Object.keys(TERMINAL_EVENT_TYPES), cases: states }, null, 2) + "\n");

const port = 7777;
const hosts = [null, "127.0.0.1:7777", "localhost:7777", "[::1]:7777", "LOCALHOST:7777", "127.0.0.1:7778", "evil.example:7777", "127.0.0.1"];
const origins = [null, "http://127.0.0.1:7777", "http://localhost:7777", "https://evil.example", "not a url", "http://127.0.0.1:1"];
const types = [null, "application/json", "application/json; charset=utf-8", "text/plain", "APPLICATION/JSON"];
const guard = [];
for (const method of ["GET", "HEAD", "OPTIONS", "POST", "post", "DELETE"]) for (const host of hosts) for (const origin of origins) for (const contentType of types) {
  guard.push({ method, host, origin, contentType, allowed: isAllowedRequest({ method, host, origin, contentType }, port) });
}
writeFileSync(join(dir, "origin_guard.json"), JSON.stringify({ port, cases: guard }) + "\n");
