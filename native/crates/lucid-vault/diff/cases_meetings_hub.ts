// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for the pure parts of desktop/meetings_hub.ts. gen.ts calls the default export with its `add`.

import { normalizeMeetingDetail, normalizeMeetingsPage, normalizeTodos, normalizeUpcoming, parseHubEndpoint, resolveHub } from "../../../../desktop/meetings_hub.ts";
import type { Add } from "./gen.ts";

const KEY = "a1".repeat(32);
const ROW = { filename: "f.enc", date: "2026-09-18 14:05", app: "zoom", title: "Pricing sync", duration: "42m", todos: 2, has_video: true };
const TODO = { todo: "draft", meeting_date: "d", app: "zoom", meeting_file: "f.enc", id: "abc", done: false };

export default function meetingsHubCases(add: Add): void {
  const endpoints = [
    "not json", "null", "5", "[]", JSON.stringify({ v: 1, port: 50123, key: KEY }), JSON.stringify({ v: 1, port: 1, key: KEY, extra: 1 }),
    JSON.stringify({ v: 1, port: 65535, key: KEY }), JSON.stringify({ v: 1, port: 65536, key: KEY }), JSON.stringify({ v: 1, port: 0, key: KEY }),
    JSON.stringify({ v: 1, port: 1.5, key: KEY }), `{"v":1.0,"port":5e3,"key":"${KEY}"}`, JSON.stringify({ v: "1", port: 5, key: KEY }),
    JSON.stringify({ v: 1, port: 5, key: KEY.toUpperCase() }), JSON.stringify({ v: 1, port: 5, key: KEY + "a" }), JSON.stringify({ v: 1, port: 5, key: KEY + "\n" }),
    JSON.stringify({ v: 1, port: 5, key: 5 }), `\ufeff${JSON.stringify({ v: 1, port: 5, key: KEY })}`,
  ];
  endpoints.forEach((e, i) => add("parse_hub_endpoint", `${i}`, e, parseHubEndpoint));

  const urls = [
    "http://127.0.0.1:6123", "http://localhost:6123/", "http://[::1]:6123", "http://127.0.0.1", "http://127.0.0.1:80", " \thttp://127.0.0.1:1\n ",
    "HTTP://LOCALHOST:5", "http://127.1:5", "http://0x7f000001:5", "http://2130706433", "http://127.0.0.1.:5", "http://[0:0:0:0:0:0:0:1]", "http://127.0.0.1:5/?",
    "http://127.0.0.1:5/#", "http://127.0.0.1:5/?a", "http://127.0.0.1:5/#a", "http://@127.0.0.1:5", "http://:@127.0.0.1", "http://u@127.0.0.1", "http://:p@127.0.0.1",
    "https://127.0.0.1", "ws://127.0.0.1", "http://127.0.0.2", "http://127.0.0.1.example.com", "http://meetings.example.com", "http://127.0.0.1/hub",
    "http://127.0.0.1//", "http://127.0.0.1/..", "http:\\\\127.0.0.1\\", "http:127.0.0.1", "http://127.0.0.1:99999", "http://127.0.0.1:0", "file:///C:/hub",
    "not a url", "127.0.0.1:5123", "http://local\thost:5", "http://%31%32%37.0.0.1", "http://[::2]", "http://[::ffff:127.0.0.1]",
  ];
  urls.forEach((u, i) => add("resolve_hub", `${i}`, u, (raw) => {
    process.env.LUCID_MEETING_HUB_URL = raw;
    process.env.LUCID_MEETING_HUB_ENDPOINT = "/nonexistent/hub-endpoint.json";
    delete process.env.LUCID_SHARED_HOST;
    const r = resolveHub();
    delete process.env.LUCID_MEETING_HUB_URL;
    delete process.env.LUCID_MEETING_HUB_ENDPOINT;
    return r;
  }));

  const pages: unknown[] = [
    null, 5, "x", [], {}, { rows: "nope" }, { locked: true, total: 9, limit: 50, offset: 3, rows: [ROW] }, { locked: "true", total: "9", rows: [ROW, ROW] },
    { total: 0, rows: [ROW, { ...ROW, filename: "" }, { ...ROW, filename: "  " }, null, 5, "s", [], { filename: 5 }] },
    { rows: [{ filename: " padded \u00a0\ufeff" }] }, { rows: [{ filename: "f", app: "", title: "", duration: "", todos: "3", has_video: "true" }] },
    { rows: [{ filename: "f", app: 4, title: 5, duration: 6, date: 7, todos: 2.5, has_video: 1 }] }, { total: -1, limit: 1.5, offset: -2, rows: [] },
  ];
  pages.forEach((p, i) => add("normalize_meetings_page", `${i}`, p, normalizeMeetingsPage));

  const details: unknown[] = [
    null, {}, { locked: true, meeting: { app: "zoom" } }, { meeting: null }, { meeting: false }, { meeting: 0 }, { meeting: "" }, { meeting: 1 }, { meeting: "x" },
    { meeting: [] }, { meeting: true }, { meeting: {} }, { locked: "yes", meeting: { app: "teams" } },
    { meeting: { filename: "own.enc", app: "zoom", start_time: "a", end_time: "b", notes: "## N\n- x\n", todos: ["x", "", "  ", 5, null, " y "], metadata: { window_title: "T" }, has_video: true } },
    { meeting: { metadata: null } }, { meeting: { metadata: 5, todos: "x" } }, { meeting: { metadata: { window_title: "" }, app: "" } },
  ];
  details.forEach((raw, i) => add("normalize_meeting_detail", `${i}`, { raw, filename: "asked.enc" }, (v) => normalizeMeetingDetail(v.raw, v.filename)));

  const todos: unknown[] = [
    null, {}, [], { todos: "x" }, { locked: true, todos: [] }, { todos: [TODO] }, { todos: [TODO, { ...TODO, id: "" }] }, { todos: [{ ...TODO, id: "  " }] },
    { todos: [{ ...TODO, todo: "\u3000" }] }, { todos: [{ ...TODO, id: " i ", todo: " t ", done: "true", app: 5 }] }, { todos: [null, 5, "x", []] }, { todos: [{ id: "1", todo: "t", done: true }] },
  ];
  todos.forEach((t, i) => add("normalize_todos", `${i}`, t, normalizeTodos));

  const upcoming: unknown[] = [
    null, {}, { next_event: null }, { next_event: false }, { next_event: 0 }, { next_event: "" }, { next_event: "x" }, { next_event: [] }, { next_event: {} },
    { next_event: { subject: "", start: "x" } }, { next_event: { subject: "  " } }, { next_event: { subject: " Board ", start: "2026" } }, { next_event: { subject: "s", start: 5 } },
  ];
  upcoming.forEach((u, i) => add("normalize_upcoming", `${i}`, u, normalizeUpcoming));
}
