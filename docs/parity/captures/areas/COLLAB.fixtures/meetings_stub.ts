// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Stand-in for the Lucid Meeting Hub /ext API, for parity captures only. Mode is read per request from stub-mode.
import { readFileSync } from "node:fs";
import { createHmac } from "node:crypto";
export const HUB_KEY = "0".repeat(63) + "1"; // fixture key, written into the QA home endpoint file by watch.sh
const MODE_FILE = new URL("./meeting-mode", import.meta.url).pathname;
const mode = () => { try { return readFileSync(MODE_FILE, "utf8").trim() || "normal"; } catch { return "normal"; } };
const TOKEN = "stub-token";
let marked = false; // the open ledger: reset by each pairing, emptied by a successful mark
const J = (o: unknown, s = 200) => new Response(JSON.stringify(o), { status: s, headers: { "content-type": "application/json" } });
const mk = (i: number, locked: boolean) => ({ filename: `2026-01-${String(14 - (i % 12)).padStart(2, "0")}_10-00_${i}.json`, date: `2026-01-${String(14 - (i % 12)).padStart(2, "0")}`, app: ["Zoom", "Teams", "Meet"][i % 3], title: locked ? "" : ["Roadmap review", "Security sync", "Sprint planning", "Customer call"][i % 4] + ` ${i + 1}`, duration: locked ? null : `${20 + i} min`, todos: locked ? 0 : i % 3, has_video: i % 2 === 0 });
const TODOS = [{ id: "t1", todo: "Send the revised roadmap to the team", meeting_date: "2026-01-14", app: "Zoom", meeting_file: mk(0, false).filename, done: false }, { id: "t2", todo: "Book the security review", meeting_date: "2026-01-13", app: "Teams", meeting_file: mk(1, false).filename, done: false }];
Bun.serve({
  port: Number(process.env.STUB_HUB_PORT ?? 8129), hostname: "127.0.0.1",
  async fetch(req) {
    const u = new URL(req.url); const m = mode();
    if (u.pathname === "/ext/hello") { const n = u.searchParams.get("nonce") ?? ""; const port = String(process.env.STUB_HUB_PORT ?? 8129); return J({ proof: createHmac("sha256", HUB_KEY).update(`lucid-hub-hello|${port}|${n}`).digest("hex") }); }
    if (u.pathname === "/" ) return new Response("stub hub", { status: 200 });
    if (u.pathname === "/ext/pair/claim") { const b = await req.json().catch(() => ({})) as any; marked = false; return b.code === "123456" ? J({ token: TOKEN }) : J({ error: "That code is not valid or has expired." }, 400); }
    if (req.headers.get("authorization") !== `Bearer ${TOKEN}`) return J({ error: "unauthorized" }, 401);
    if (u.pathname === "/ext/meetings") {
      const q = (u.searchParams.get("q") ?? "").toLowerCase();
      if (q === "xerror") return J({ error: "The Hub could not read its index." }, 500);
      if (q === "xlocked") return J({ locked: true, total: 3, limit: 50, offset: 0, rows: [0, 1, 2].map((i) => mk(i, true)) });
      if (q === "xnomatch" || q === "xempty") return J({ locked: false, total: 0, limit: 50, offset: 0, rows: [] });
      if (q === "xmany") return J({ locked: false, total: 80, limit: 50, offset: 0, rows: Array.from({ length: 50 }, (_, i) => mk(i, false)) });
      if (m === "empty") return J({ locked: false, total: 0, limit: 50, offset: 0, rows: [] });
      const rows = Array.from({ length: 6 }, (_, i) => mk(i, false)).filter((r) => !q || r.title.toLowerCase().includes(q));
      return J({ locked: false, total: rows.length, limit: 50, offset: 0, rows });
    }
    if (u.pathname === "/ext/todos" && u.searchParams.get("open")) return mode() === "todofail" ? J({ error: "x" }, 500) : J({ locked: false, todos: marked ? [] : [TODOS[0]] });
    if (u.pathname === "/ext/premeeting") return J({ next_event: { subject: "Design review with Platform", start: "2026-01-15T14:00:00Z" } });
    if (u.pathname === "/ext/todos/mark") { if (m === "markfail") return J({ error: "The Hub could not update that action item." }, 500); const b = await req.json() as any; marked = !!b.done; return J({ todo: { ...TODOS[0], id: b.id, done: !!b.done } }); }
    if (u.pathname.startsWith("/ext/meeting/")) {
      if (m === "slowdetail") await new Promise((r) => setTimeout(r, 5000));
      const f = decodeURIComponent(u.pathname.slice(13)); const idx = Number(f.match(/_(\d+)\.json$/)?.[1] ?? 0);
      if (idx === 2) return J({ error: "The Hub could not open this meeting." }, 500);
      if (idx === 3) return J({ locked: true, meeting: null });
      const notes = idx === 1 ? "" : "## Summary\nThe team agreed the Q1 roadmap and the security review date.\n\n## Decisions\n- Ship the parity captures before the Rust port starts\n- Keep the relay self-hosted\n\n## Action Items\n- Send the revised roadmap to the team\n- Book the security review\n";
      return J({ meeting: { filename: f, app: "Zoom", start_time: "2026-01-14T10:00:00Z", end_time: "2026-01-14T10:40:00Z", notes, todos: idx === 1 ? [] : ["Send the revised roadmap to the team", "Book the security review"], has_video: false, metadata: { window_title: mk(idx, false).title } } });
    }
    return J({ error: "not found" }, 404);
  },
});
console.log("stub hub on", process.env.STUB_HUB_PORT ?? 8129);
